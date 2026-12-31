use mlua::{Error, Result, Table};
use naive_ui::{Paint, Theme};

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

pub(super) fn install(runtime: &super::Runtime) -> Result<()> {
    let lua = &runtime.lua;
    let api: Table = lua.globals().get("naive")?;
    let transcript: Table = api.get("transcript")?;
    transcript
        .get::<mlua::Function>("_validate")?
        .call::<()>(())?;
    transcript.get::<u16>("gutter")?;
    for name in ["prompt", "message"] {
        let spec: Table = transcript.get::<Table>("blocks")?.get(name)?;
        for size in ["margin", "padding", "top", "bottom", "before", "after"] {
            spec.get::<Option<u8>>(size)?;
        }
    }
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
        current.replace(Theme { styles }.into());
        Ok(())
    })?;
    runtime
        .lent
        .get::<mlua::Function>("attach_theme")?
        .call(publish)
}
