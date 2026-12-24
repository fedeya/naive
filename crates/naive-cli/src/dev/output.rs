use mlua::{Function, IntoLuaMulti, Lua, MultiValue};
use naive_tui::Picture;
use ratatui::{
    buffer::Cell,
    style::{Color, Modifier},
};
use std::sync::Arc;
use unicode_width::UnicodeWidthStr;

// Continuation cells retain their background but have no glyph of their own.
fn glyph<'a>(cell: &'a Cell, x: usize, next: &mut usize) -> &'a str {
    if x > 0 && x < *next {
        return "";
    }
    *next = x + cell.symbol().width().max(1);
    cell.symbol()
}

pub fn text(pic: &Picture) -> String {
    let b = pic.buffer();
    b.content
        .chunks(b.area.width as usize)
        .map(|row| {
            let mut next = 0;
            let line: String = row
                .iter()
                .enumerate()
                .map(|(x, c)| glyph(c, x, &mut next))
                .collect();
            line.trim_end().to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn color(c: Color) -> Option<String> {
    match c {
        Color::Rgb(r, g, b) => Some(format!("#{r:02x}{g:02x}{b:02x}")),
        _ => None,
    }
}

/// Keep the captured frame alive even if the client draws again mid-iteration.
pub fn iter(lua: &Lua, pic: Arc<Picture>) -> mlua::Result<Function> {
    let mut index = 0;
    let mut next = 0;
    lua.create_function_mut(move |lua, ()| {
        let buffer = pic.buffer();
        let Some(cell) = buffer.content.get(index) else {
            return Ok(MultiValue::new());
        };
        let width = buffer.area.width as usize;
        let (x, y) = (index % width, index / width);
        let symbol = glyph(cell, x, &mut next);
        index += 1;
        (
            x,
            y,
            symbol,
            color(cell.fg),
            color(cell.bg),
            cell.modifier.contains(Modifier::BOLD),
            cell.modifier.contains(Modifier::ITALIC),
        )
            .into_lua_multi(lua)
    })
}
