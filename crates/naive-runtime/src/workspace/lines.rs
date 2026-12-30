use mlua::{Error, Result, Table, Value};
use naive_client::ItemId;
use naive_ui::{Line, Span};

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
                let source: String = span.raw_get("text")?;
                out.push(Span {
                    text: clean(display(&span, &source)?.unwrap_or(source)),
                    style: span.raw_get::<Option<String>>("style")?.unwrap_or_default(),
                    background: span.raw_get::<Option<String>>("background")?,
                    bold: span.raw_get::<Option<bool>>("bold")?.unwrap_or(false),
                    italic: span.raw_get::<Option<bool>>("italic")?.unwrap_or(false),
                });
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

pub(crate) fn placements(parts: &Table, line: &mut Line) -> Result<()> {
    use std::sync::Arc;
    use unicode_width::UnicodeWidthStr;
    line.background = parts.raw_get("background")?;
    let spans = &line.spans;
    let graphics = &mut line.graphics;
    let mut place = |column, data: mlua::AnyUserData| -> Result<()> {
        let pixels = data.borrow::<Arc<naive_ui::PixelRow>>()?;
        graphics.push((column, Arc::clone(&pixels)));
        Ok(())
    };
    if let Some(data) = parts.raw_get::<Option<mlua::AnyUserData>>("pixels")? {
        let prefix: usize = spans.iter().map(|s| s.text.width()).sum();
        place(prefix.min(u16::MAX as usize) as u16, data)?;
    }
    if let Some(images) = parts.raw_get::<Option<Table>>("graphics")? {
        for image in images.sequence_values::<Table>() {
            let image = image?;
            place(image.raw_get("column")?, image.raw_get("pixels")?)?;
        }
    }
    Ok(())
}

pub(crate) fn lines(value: Value, height: u16) -> Result<Vec<Line>> {
    match value {
        Value::String(_) => Ok(vec![styled(value)?]),
        Value::Table(rows) => rows
            .sequence_values::<Value>()
            .take(height.into())
            .map(|row| styled(row?))
            .collect(),
        _ => Err(Error::runtime("Expected text or an array of lines")),
    }
}
