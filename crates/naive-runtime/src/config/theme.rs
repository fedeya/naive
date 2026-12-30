use mlua::{Error, Result, Table};
use naive_ui::{MessageStyle, Paint, Span, Theme};

fn rgb(hex: Option<String>) -> Result<Option<[u8; 3]>> {
    hex.map(|value| {
        let rgb = value
            .strip_prefix('#')
            .filter(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .ok_or_else(|| Error::runtime(format!("Expected #RRGGBB, got {value}")))?;
        let [_, r, g, b] = rgb.to_be_bytes();
        Ok([r, g, b])
    })
    .transpose()
}

fn block(spec: Table) -> Result<MessageStyle> {
    let prefix = if let Some(span) = spec.get::<Option<Table>>("prefix")? {
        Span {
            text: span.get::<String>("text")?.replace(char::is_control, " "),
            style: span.get::<Option<String>>("style")?.unwrap_or_default(),
            background: span.get::<Option<String>>("background")?,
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

pub(super) fn install(runtime: &super::Runtime) -> Result<()> {
    let lua = &runtime.lua;
    let api: Table = lua.globals().get("naive")?;
    let highlights: Table = api.get::<Table>("ui")?.get("highlight")?;
    let transcript: Table = api.get("transcript")?;
    transcript
        .get::<mlua::Function>("_validate")?
        .call::<()>(())?;
    let blocks: Table = transcript.get("blocks")?;
    let gutter = transcript.get("gutter")?;
    let prompt = block(blocks.get("prompt")?)?;
    let message = block(blocks.get("message")?)?;
    let current = runtime.theme.clone();
    let publish = lua.create_function(move |_, groups: Table| {
        let mut styles = std::collections::HashMap::new();
        for pair in groups.pairs::<String, Table>() {
            let (key, spec) = pair?;
            styles.insert(
                key,
                Paint {
                    fg: rgb(spec.get("fg")?)?,
                    bg: rgb(spec.get("bg")?)?,
                    bold: spec.get("bold")?,
                    italic: spec.get("italic")?,
                    underline: spec.get("underline")?,
                    strikethrough: spec.get("strikethrough")?,
                    reverse: spec.get("reverse")?,
                    lit: spec.get::<Option<bool>>("dim")? == Some(false),
                },
            );
        }
        current.replace(
            Theme {
                styles,
                gutter,
                prompt: prompt.clone(),
                message: message.clone(),
            }
            .into(),
        );
        Ok(())
    })?;
    highlights.get::<mlua::Function>("_attach")?.call(publish)
}
