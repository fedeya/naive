use mlua::{Error, Lua, Result, Table};
use naive_ui::{MessageStyle, Paint, Span, Theme};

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

pub(super) fn parse(lua: &Lua) -> Result<Theme> {
    let api: Table = lua.globals().get("naive")?;
    let theme: Table = api.get::<Table>("ui")?.get("theme")?;
    let transcript: Table = api.get("transcript")?;
    transcript
        .get::<mlua::Function>("_validate")?
        .call::<()>(())?;
    let blocks: Table = transcript.get("blocks")?;
    let palette = colors(theme.get("colors")?)?;
    let backgrounds = colors(theme.get("backgrounds")?)?;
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
        let background = spec
            .get::<Option<String>>("background")?
            .map(|name| {
                backgrounds.get(&name).copied().ok_or_else(|| {
                    Error::runtime(format!("Unknown theme background {name} for {key}"))
                })
            })
            .transpose()?;
        styles.insert(
            key,
            Paint {
                color,
                background,
                bold: spec.get("bold")?,
                italic: spec.get("italic")?,
            },
        );
    }
    Ok(Theme {
        styles,
        backgrounds,
        gutter: transcript.get("gutter")?,
        prompt: block(blocks.get("prompt")?)?,
        message: block(blocks.get("message")?)?,
    })
}
