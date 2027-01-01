use mlua::{Error, Result, Table, Value};
use naive_client::ItemId;
use naive_ui::{Border, FrameView, Line, Span, TextLayout};

pub(crate) fn display(span: &Table, source: &str) -> Result<Option<String>> {
    use unicode_width::UnicodeWidthStr;
    match span.raw_get::<Value>("display")? {
        Value::Nil => Ok(None),
        Value::String(value) => {
            let text = value.to_str()?;
            if source.is_empty() || text.width() == 0 || text.chars().any(char::is_control) {
                return Err(Error::runtime(
                    "display requires nonempty source and visible single-line text",
                ));
            }
            Ok(Some(text.to_string()))
        }
        _ => Err(Error::runtime("expected a UTF-8 display string")),
    }
}

fn clean(text: String) -> String {
    if text.bytes().all(|b| (0x20..0x7f).contains(&b)) || !text.chars().any(char::is_control) {
        text
    } else {
        text.replace(char::is_control, " ")
    }
}

pub(crate) fn item_key(value: Value) -> Result<ItemId> {
    match value {
        Value::String(s) if !s.as_bytes().is_empty() => Ok(ItemId::Text(s.to_str()?.to_string())),
        Value::Integer(i) => Ok(ItemId::Integer(i)),
        _ => Err(Error::runtime("Expected a string or integer item ID")),
    }
}

pub(crate) enum Controls {
    Clean,
    SingleLine,
}

pub(crate) fn parse_span(t: &Table, policy: Controls) -> Result<Span> {
    let Value::String(text) = t.get("text")? else {
        return Err(Error::runtime("expected a UTF-8 source line"));
    };
    let text = text.to_str()?.to_string();
    if matches!(policy, Controls::SingleLine) && text.contains(['\n', '\r']) {
        return Err(Error::runtime("expected a UTF-8 source line"));
    }
    let style = match t.get::<Value>("style")? {
        Value::Nil => String::new(),
        Value::String(s) => s.to_str()?.to_string(),
        _ => return Err(Error::runtime("expected a highlight name")),
    };
    let background = match t.get::<Value>("background")? {
        Value::Nil => None,
        Value::String(s) => Some(s.to_str()?.to_string()),
        _ => return Err(Error::runtime("expected a highlight name")),
    };
    Ok(Span {
        text: match policy {
            Controls::Clean => clean(text),
            Controls::SingleLine => text,
        },
        style,
        background,
        bold: t.get("bold")?,
        italic: t.get("italic")?,
    })
}

type Strip = std::sync::Arc<naive_ui::PixelRow>;
type Graphics = (Option<Strip>, Vec<(u16, Strip)>);

pub(crate) fn graphics(style: &Table) -> Result<Graphics> {
    use mlua::AnyUserData;
    use std::sync::Arc;
    let pixels = style
        .raw_get::<Option<AnyUserData>>("pixels")?
        .map(|data| {
            data.borrow::<Arc<naive_ui::PixelRow>>()
                .map(|p| Arc::clone(&p))
        })
        .transpose()?;
    let mut graphics = Vec::new();
    if let Some(images) = style.raw_get::<Option<Table>>("graphics")? {
        for image in images.sequence_values::<Table>() {
            let image = image?;
            let column: u16 = image.raw_get("column")?;
            let data: AnyUserData = image.raw_get("pixels")?;
            let pixels = data.borrow::<Arc<naive_ui::PixelRow>>()?;
            graphics.push((column, Arc::clone(&pixels)));
        }
    }

    Ok((pixels, graphics))
}

pub(crate) fn line(value: Value) -> Result<Vec<Span>> {
    match value {
        Value::String(text) => Ok(vec![Span {
            text: clean(text.to_string_lossy()),
            ..Default::default()
        }]),
        Value::Table(spans) => {
            let count = spans.raw_len();
            let mut out = Vec::with_capacity(count);
            for i in 1..=count {
                let span: Table = spans.raw_get(i)?;
                let mut run = parse_span(&span, Controls::Clean)?;
                if let Some(text) = display(&span, &run.text)? {
                    run.text = text;
                }
                out.push(run);
            }
            Ok(out)
        }
        _ => Err(Error::runtime("Expected text or a line of spans")),
    }
}

pub(super) fn styled(row: Value) -> Result<Line> {
    let mut line = Line {
        spans: line(row.clone())?,
        graphics: vec![],
        background: None,
    };
    if let Value::Table(parts) = row {
        placements(&parts, &mut line)?
    }
    Ok(line)
}

fn placements(parts: &Table, line: &mut Line) -> Result<()> {
    use unicode_width::UnicodeWidthStr;
    line.background = parts.raw_get("background")?;
    let (pixels, images) = graphics(parts)?;
    if let Some(pixels) = pixels {
        let prefix: usize = line.spans.iter().map(|s| s.text.width()).sum();
        line.graphics
            .push((prefix.min(u16::MAX as usize) as u16, pixels));
    }
    line.graphics.extend(images);
    Ok(())
}

pub(super) fn plain_lines(text: &str, offset: usize, height: u16) -> Vec<Line> {
    text.lines()
        .skip(offset)
        .take(height.into())
        .map(|s| Line {
            graphics: vec![],
            spans: vec![Span {
                text: clean(s.into()),
                ..Default::default()
            }],
            background: None,
        })
        .collect()
}

pub(crate) fn lines(value: Value, height: u16) -> Result<Vec<Line>> {
    match value {
        Value::String(text) => Ok(plain_lines(&text.to_string_lossy(), 0, height)),
        Value::Table(rows) => rows
            .sequence_values::<Value>()
            .take(height.into())
            .map(|row| styled(row?))
            .collect(),
        _ => Err(Error::runtime("Expected text or an array of lines")),
    }
}

fn label(node: &Table, key: &str) -> Result<Vec<Span>> {
    match node.get::<Value>(key)? {
        Value::Nil => Ok(Vec::new()),
        value => line(value),
    }
}

pub(crate) fn expected(field: &str, kind: &str, value: &Value) -> Error {
    Error::runtime(format!("{field} must be {kind}, got {}", value.type_name()))
}

fn border(value: Value) -> Result<Border> {
    let name = match &value {
        Value::Nil => return Ok(Border::default()),
        Value::String(name) => name.to_string_lossy(),
        other => {
            return Err(expected(
                "Frame border",
                "\"none\", \"single\", \"rounded\" or \"double\"",
                other,
            ));
        }
    };
    match name.as_str() {
        "none" => Ok(Border::None),
        "single" => Ok(Border::Single),
        "rounded" => Ok(Border::Rounded),
        "double" => Ok(Border::Double),
        _ => Err(Error::runtime(format!(
            "Unknown frame border: {name}. Use \"none\", \"single\", \"rounded\" or \"double\""
        ))),
    }
}

pub(crate) fn frame(node: &Table) -> Result<FrameView> {
    Ok(FrameView {
        title: label(node, "title")?,
        status: label(node, "status")?,
        footer: label(node, "footer")?,
        style: node.get::<Option<String>>("style")?.unwrap_or_default(),
        border: border(node.get("border")?)?,
        background: node.get("background")?,
        padding: node.get::<Option<u16>>("padding")?.unwrap_or(1),
        top: node.get::<Option<u16>>("top")?.unwrap_or(1),
        bottom: node.get::<Option<u16>>("bottom")?.unwrap_or(1),
        target: node.get("target")?,
        margin_top: node.get::<Option<u8>>("margin_top")?.unwrap_or(0),
    })
}

pub(crate) fn text_layout(node: &Table) -> Result<TextLayout> {
    Ok(TextLayout {
        wrap: node.get("wrap")?,
        offset: node.get::<Option<u16>>("offset")?.unwrap_or(0),
        from_end: node.get("from_end")?,
    })
}

#[test]
fn span_controls_preserve_source_tabs_and_clean_display_rows() {
    let lua = mlua::Lua::new();
    let span = lua.create_table().unwrap();
    span.set("text", "a\tb").unwrap();
    assert_eq!(
        parse_span(&span, Controls::SingleLine).unwrap().text,
        "a\tb"
    );
    assert_eq!(parse_span(&span, Controls::Clean).unwrap().text, "a b");
    span.set("text", "a\r\nb").unwrap();
    assert!(parse_span(&span, Controls::SingleLine).is_err());
    assert_eq!(parse_span(&span, Controls::Clean).unwrap().text, "a  b");
}
