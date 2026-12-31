use mlua::{Error, Lua, Result, Table, Value};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Wrapped lines share one set of cell bounds and image sources. A plugin
/// can extend the row after its last line even when captions differ in height.
pub(crate) fn html_lines(lua: &Lua, rows: Vec<naive_ui::TextRow>, width: usize) -> Result<Table> {
    let lines = styled_rows(lua, &rows, width)?;
    let mut offset = 0;
    let bounds = |row: &naive_ui::TextRow| {
        let cells = row.cells.as_ref();
        cells.map(|cells| (cells.row, cells.columns.clone()))
    };
    for group in rows.chunk_by(|a, b| bounds(a) == bounds(b)) {
        let first = offset;
        offset += group.len();
        let Some(bounds) = &group[0].cells else {
            continue;
        };
        if bounds.columns.is_empty() || group.iter().all(|r| r.actions.is_empty()) {
            continue;
        }
        let cells = lua.create_table()?;
        for range in bounds.columns.iter() {
            let cell = lua.create_table()?;
            cell.set("column", range.start)?;
            cell.set("width", range.len())?;
            let mut sources = Vec::new();
            for image in group.iter().flat_map(|r| &r.actions) {
                if range.contains(&image.range.start)
                    && sources.last() != Some(&image.value.as_ref())
                {
                    sources.push(image.value.as_ref());
                }
            }
            cell.set("images", sources)?;
            cells.raw_push(cell)?;
        }
        for index in first..offset {
            lines
                .raw_get::<Table>(index + 1)?
                .set("cells", cells.clone())?;
        }
    }
    Ok(lines)
}

/// Rows that fit the width, for Lua to place in a dialog.
pub(crate) fn styled_rows<R: std::borrow::Borrow<naive_ui::TextRow>>(
    lua: &Lua,
    rows: impl AsRef<[R]>,
    width: usize,
) -> Result<Table> {
    project_rows(lua, rows, Some(width))
}

pub(crate) fn project_rows<R: std::borrow::Borrow<naive_ui::TextRow>>(
    lua: &Lua,
    rows: impl AsRef<[R]>,
    grid: Option<usize>,
) -> Result<Table> {
    let rows = rows.as_ref();
    let lines = lua.create_table_with_capacity(rows.len(), 0)?;
    let mut last_block: Option<(*const naive_ui::CodeBlock, Table)> = None;
    let mut block_id = 0usize;
    for row in rows {
        let row = row.borrow();
        let line = lua.create_table()?;
        let mut skip = 0;
        if grid.is_none() {
            if row.rule {
                line.raw_set("rule", true)?;
            }
            if let Some((prefix, rest)) = row.logical_prefix() {
                skip = prefix.len();
                if row.decorative_prefix() {
                    line.raw_set("prefix", prefix)?;
                }
                line.raw_set("continuation", rest)?;
            }
        }
        let prefix = (skip > 0 && row.decorative_prefix())
            .then(|| lua.create_table())
            .transpose()?;
        let mut column = row.inset;
        for (text, style) in row.spans() {
            let push = |parts: &Table,
                        text: &str,
                        display: Option<&str>,
                        action: Option<&naive_ui::TextAction>|
             -> Result<()> {
                let span = lua.create_table_with_capacity(0, 2)?;
                span.raw_set("text", text)?;
                if let Some(display) = display {
                    span.raw_set("display", display)?;
                }
                if !style.tone.is_empty() {
                    span.raw_set("style", style.tone)?;
                }
                if style.bold {
                    span.raw_set("bold", true)?;
                }
                if style.italic {
                    span.raw_set("italic", true)?;
                }
                if let Some(action) = action {
                    span.raw_set("action", &*action.value)?;
                    span.raw_set("underline", action.underline)?;
                }
                parts.raw_push(span)
            };
            let cut = skip.min(text.len());
            skip -= cut;
            if cut > 0 {
                if let Some(prefix) = &prefix {
                    push(prefix, &text[..cut], None, None)?;
                } else {
                    for (source, display) in row.markers(&text[..cut]) {
                        push(&line, source, display, None)?;
                    }
                }
            }
            let text = &text[cut..];
            if text.is_empty() {
                continue;
            }
            if grid.is_some() || row.actions.is_empty() {
                push(&line, text, None, None)?;
                continue;
            }
            let mut start = 0;
            let mut active = None;
            for (i, glyph) in text.grapheme_indices(true) {
                let index = row.actions.partition_point(|a| a.range.end <= column);
                let action = row.actions.get(index).filter(|a| a.range.contains(&column));
                if active != action {
                    if i > start {
                        push(&line, &text[start..i], None, active)?;
                    }
                    start = i;
                    active = action;
                }
                column += if glyph == "\t" { 4 } else { glyph.width() };
            }
            push(&line, &text[start..], None, active)?;
        }
        if let Some(prefix) = prefix {
            line.raw_set("prefix_spans", prefix)?;
        }
        if let Some(level) = row.heading {
            line.raw_set("heading", level)?;
        }
        if let Some(background) = row.background {
            line.raw_set("background", background)?;
        }
        if let Some(block) = &row.code_block {
            let ptr = std::sync::Arc::as_ptr(block);
            let entry = match &last_block {
                Some((prev, table)) if *prev == ptr => table.clone(),
                _ => {
                    block_id += 1;
                    let table = lua.create_table_with_capacity(0, 3)?;
                    table.raw_set("id", block_id)?;
                    table.raw_set("language", &*block.language)?;
                    table.raw_set("text", &*block.text)?;
                    last_block = Some((ptr, table.clone()));
                    table
                }
            };
            line.raw_set("code_block", entry)?;
        }
        if let (Some(width), Some(_)) = (grid, row.background) {
            let space = width.saturating_sub(row.text.width());
            let span = lua.create_table_with_capacity(0, 1)?;
            span.raw_set("text", " ".repeat(space))?;
            line.raw_push(span)?;
        }
        lines.raw_push(line)?;
    }
    Ok(lines)
}

pub(crate) fn parse_thumbnail(source: &Table) -> Result<naive_ui::Thumbnail> {
    let rgba: mlua::LuaString = source.get("rgba")?;
    let mut image = naive_ui::Thumbnail::new(
        &rgba.as_bytes(),
        source.get("columns")?,
        source.get("rows")?,
    )
    .ok_or_else(|| Error::runtime("Invalid image body"))?;
    if let (Ok(w @ 1..), Ok(h @ 1..)) = (source.get("width"), source.get("height")) {
        image.size = (w, h);
    }
    image.graphic = thumbnail_graphic(source)?.map(std::sync::Arc::new);
    if image.graphic.is_none()
        && let Value::String(key) = source.get("graphic")?
    {
        image.graphic = Some(std::sync::Arc::new(naive_ui::Graphic {
            key: key.to_string_lossy(),
            pixels: naive_ui::Pixels::Pending,
            ..Default::default()
        }));
    }
    Ok(image)
}

pub(crate) fn thumbnail_graphic(source: &Table) -> Result<Option<naive_ui::Graphic>> {
    let graphic = match source.get("graphic")? {
        Value::String(key) => {
            let key = key.to_string_lossy();
            naive_backend::graphic(&key).map(|data| (key, None, data))
        }
        Value::UserData(data) => data.borrow::<naive_backend::OriginalImage>()?.get(),
        _ => None,
    };
    Ok(graphic.map(|(key, group, data)| png_grouped(key, group, data)))
}

pub(super) fn png(key: String, data: naive_backend::Graphic) -> naive_ui::Graphic {
    png_grouped(key, None, data)
}

fn png_grouped(
    key: String,
    group: Option<std::sync::Arc<str>>,
    data: naive_backend::Graphic,
) -> naive_ui::Graphic {
    naive_ui::Graphic {
        key,
        group,
        width: data.width,
        height: data.height,
        pixels: naive_ui::Pixels::Png,
        data: data.png,
    }
}
