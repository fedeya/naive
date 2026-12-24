use mlua::{Error, Lua, Result, Table};
use naive_ui::{MessageStyle, Paint, Span, Spinner, Theme};

fn colors(table: Table) -> Result<std::collections::HashMap<String, [u8; 3]>> {
    table
        .pairs::<String, String>()
        .map(|pair| {
            let (name, value) = pair?;
            let rgb = value
                .strip_prefix('#')
                .filter(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .ok_or_else(|| {
                    Error::runtime(format!("Expected #RRGGBB for theme color {name}"))
                })?;
            let [_, r, g, b] = rgb.to_be_bytes();
            Ok((name, [r, g, b]))
        })
        .collect()
}

fn block(spec: Table) -> Result<MessageStyle> {
    let prefix = if let Some(span) = spec.get::<Option<Table>>("prefix")? {
        Span {
            text: span.get::<String>("text")?.replace(char::is_control, " "),
            style: span.get::<Option<String>>("style")?.unwrap_or_default(),
            bold: span.get("bold")?,
            italic: span.get("italic")?,
        }
    } else {
        Span::default()
    };
    let cells = |key| Ok::<_, Error>(spec.get::<Option<u8>>(key)?.unwrap_or_default());
    Ok(MessageStyle {
        background: spec.get("background")?,
        prefix,
        margin: cells("margin")?,
        padding: cells("padding")?,
        top: cells("top")?,
        bottom: cells("bottom")?,
        before: cells("before")?,
        after: cells("after")?,
    })
}

fn spinner(spec: Table) -> Result<Spinner> {
    let interval = spec.get::<u32>("interval")?;
    let frames = spec
        .get::<Table>("frames")?
        .sequence_values()
        .map(|frame| crate::workspace::line(frame?))
        .collect::<Result<Vec<_>>>()?;
    if interval < 16 || frames.is_empty() {
        return Err(Error::runtime(
            "A spinner needs at least one frame and an interval of at least 16 ms",
        ));
    }
    Ok(Spinner {
        interval: std::time::Duration::from_millis(interval.into()),
        frames,
    })
}

pub(super) fn parse(lua: &Lua) -> Result<Theme> {
    let api: Table = lua.globals().get("naive")?;
    let theme: Table = api.get::<Table>("ui")?.get("theme")?;
    let transcript: Table = api.get("transcript")?;
    let blocks: Table = transcript.get("blocks")?;
    let palette = colors(theme.get("colors")?)?;
    let mut styles = std::collections::HashMap::new();
    for (key, &color) in &palette {
        styles.insert(
            key.clone(),
            Paint {
                color,
                ..Default::default()
            },
        );
    }
    for pair in theme.get::<Table>("styles")?.pairs::<String, Table>() {
        let (key, spec) = pair?;
        let name = spec.get::<String>("color")?;
        let color = *palette
            .get(&name)
            .ok_or_else(|| Error::runtime(format!("Unknown theme color {name} for {key}")))?;
        styles.insert(
            key,
            Paint {
                color,
                bold: spec.get("bold")?,
                italic: spec.get("italic")?,
            },
        );
    }
    Ok(Theme {
        styles,
        backgrounds: colors(theme.get("backgrounds")?)?,
        progress: transcript
            .get::<Table>("progress")?
            .pairs::<String, mlua::Value>()
            .map(|pair| {
                let (key, value) = pair?;
                Ok((key, crate::workspace::line(value)?))
            })
            .collect::<Result<_>>()?,
        activity_before: transcript.get("activity_before")?,
        spinner: transcript
            .get::<Option<Table>>("spinner")?
            .map(spinner)
            .transpose()?,
        gutter: transcript.get("gutter")?,
        prompt: block(blocks.get("prompt")?)?,
        message: block(blocks.get("message")?)?,
    })
}
