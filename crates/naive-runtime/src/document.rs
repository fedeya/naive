//! Private bridge from an immutable Lua layout to the shared text engine.
use crate::modal::Grammar;
use mlua::{AnyUserData, Lua, Result, Table, UserData};
use naive_client::modal::{Mode, Op, Shape};
use naive_ui::vim::{Cursor, Selection, Source, document::Document};
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub(crate) struct Resolved(pub naive_client::ModalAction);
impl UserData for Resolved {}

struct Index(Document);
impl UserData for Index {}

pub(crate) fn name(shape: Shape) -> &'static str {
    match shape {
        Shape::Character => "character",
        Shape::Line => "line",
        Shape::Block => "block",
    }
}

fn endpoint(doc: &Document, t: &Table, key: &str) -> Result<Option<usize>> {
    let Some(pos) = t.get::<Option<Table>>(key)? else {
        return Ok(None);
    };
    Ok(doc.offset(
        pos.get::<usize>("index")?.saturating_sub(1),
        pos.get("byte")?,
    ))
}

fn selection(doc: &Document, t: &Table, at: usize) -> Result<Option<Selection>> {
    let shape = match t.get::<Option<String>>("shape")?.as_deref() {
        Some("line") => Shape::Line,
        Some("block") => Shape::Block,
        _ => Shape::Character,
    };
    Ok(endpoint(doc, t, "anchor")?.map(|a| doc.visual(a, at, shape)))
}

fn input(
    lua: &Lua,
    grammar: &Grammar,
    doc: &Document,
    state: Table,
    keys: mlua::Value,
) -> Result<Option<Table>> {
    let Some(at) = endpoint(doc, &state, "cursor")? else {
        return Ok(None);
    };
    let mut anchor = endpoint(doc, &state, "anchor")?;
    let mut shape = selection(doc, &state, at)?.map(|s| s.shape);
    let mode = shape.map_or(Mode::Normal, Mode::Visual);
    let cmd = match keys {
        mlua::Value::UserData(data) => data.take::<Resolved>()?.0,
        mlua::Value::String(keys) => {
            let Some(cmd) = grammar.reader_command(&keys.to_str()?, mode)? else {
                return Ok(None);
            };
            cmd
        }
        _ => return Ok(None),
    };
    let mut c = Cursor {
        at,
        layout: None,
        goal: state
            .get::<Option<usize>>("goal")?
            .map(|g| (state.get::<bool>("display").unwrap_or(false), g)),
        find: state.get::<Option<String>>("find")?.and_then(|s| {
            let mut chars = s.chars();
            Some((chars.next()?, chars.next()?))
        }),
    };
    let out = lua.create_table()?;
    out.set("register", cmd.register.map(|ch| ch.to_string()))?;
    match cmd.action {
        Op::Put | Op::Before => {
            out.set("put", cmd.count.max(1))?;
            out.set("before", cmd.action == Op::Before)?;
            return Ok(Some(out));
        }
        Op::Begin(kind) => {
            anchor = Some(anchor.unwrap_or(at));
            shape = Some(kind);
        }
        Op::End | Op::Cancel => {
            anchor = None;
            shape = None;
        }
        Op::Swap => {
            if let Some(ref mut other) = anchor {
                std::mem::swap(other, &mut c.at)
            }
        }
        Op::Move if cmd.target.primitive() == "fold" => {
            out.set("fold", true)?;
            return Ok(Some(out));
        }
        Op::Move | Op::Select | Op::Yank | Op::Operator => {
            let range = if cmd.action == Op::Yank && shape.is_some() {
                selection(doc, &state, at)?
            } else {
                doc.resolve(&mut c, &cmd)
            };
            let Some(range) = range else {
                // A failed find still becomes the target of ; and ,.
                if cmd.argument.is_some()
                    && let Some((dir, arg)) = c.find
                {
                    out.set("find", format!("{dir}{arg}"))?;
                    return Ok(Some(out));
                }
                return Ok(None);
            };
            if cmd.action == Op::Select {
                anchor = Some(doc.normal(range.span.start));
                shape = Some(range.shape);
            } else if matches!(cmd.action, Op::Yank | Op::Operator) {
                if shape.is_none() && range.span.is_empty() && range.shape == Shape::Character {
                    return Ok(None);
                }
                out.set("text", doc.copy(&range))?;
                if range.shape == Shape::Line {
                    out.set("last_row", doc.position(range.span.end).0 + 1)?;
                }
                if cmd.action == Op::Operator {
                    let span = lua.create_table()?;
                    span.set("start", range.span.start)?;
                    span.set("end", range.span.end)?;
                    out.set("range", span)?;
                    out.set("count", cmd.count.max(1))?;
                    out.set("count_given", cmd.count != 0)?;
                }
                out.set("kind", name(range.shape))?;
                c.at = doc.normal(range.span.start);
                anchor = None;
                shape = None;
                c.goal = None;
            }
            out.set("target", cmd.target.primitive())?;
        }
        _ => return Ok(None),
    }
    let position = |p| -> Result<Table> {
        let (row, byte) = doc.position(p);
        let t = lua.create_table()?;
        t.set("index", row + 1)?;
        t.set("byte", byte)?;
        Ok(t)
    };
    out.set("cursor", position(c.at)?)?;
    out.set("anchor", anchor.map(position).transpose()?)?;
    out.set("shape", shape.map(name))?;
    out.set("find", c.find.map(|(a, b)| format!("{a}{b}")))?;
    if let Some((display, goal)) = c.goal {
        out.set("goal", goal)?;
        out.set("display", display)?;
    }
    Ok(Some(out))
}

pub fn install(lua: &Lua, lent: &Table, grammar: Rc<Grammar>) -> Result<()> {
    lent.set("reader_keys", grammar.reader_keys())?;
    let grammar = Rc::downgrade(&grammar);
    lent.set(
        "source",
        lua.create_function(|_, ()| Ok(Index(Document::default())))?,
    )?;
    lent.set(
        "wrap_source",
        lua.create_function(
            |lua, (text, width, index, words): (String, usize, AnyUserData, Option<bool>)| {
                let rows = lua.create_table()?;
                for (offset, row) in index.borrow_mut::<Index>()?.0.append_wrapped(
                    text,
                    width,
                    words.unwrap_or(false),
                ) {
                    let part = lua.create_table()?;
                    part.set("byte", offset)?;
                    part.set("text", row)?;
                    rows.raw_push(part)?;
                }
                Ok(rows)
            },
        )?,
    )?;
    lent.set(
        "reuse_source",
        lua.create_function(|_, (to, from, number): (AnyUserData, AnyUserData, usize)| {
            let source = from.borrow::<Index>()?;
            let mut target = to.borrow_mut::<Index>()?;
            number
                .checked_sub(1)
                .and_then(|i| target.0.append_indexed(&source.0, i))
                .ok_or_else(|| mlua::Error::runtime("invalid source line"))
        })?,
    )?;
    lent.set(
        "display_byte",
        lua.create_function(
            |_, (index, row, byte, text): (AnyUserData, usize, usize, mlua::BorrowedStr)| {
                let source = index.borrow::<Index>()?;
                let Some(mut cells) = source.0.row_column(row - 1, byte) else {
                    return Ok(None);
                };
                for (offset, glyph) in text.grapheme_indices(true) {
                    if cells == 0 {
                        return Ok(Some(offset));
                    }
                    cells = cells.saturating_sub(glyph.width());
                }
                Ok(Some(text.len()))
            },
        )?,
    )?;
    lent.set(
        "source_byte",
        lua.create_function(|_, (index, row, byte): (AnyUserData, usize, usize)| {
            let source = index.borrow::<Index>()?;
            let doc = &source.0;
            Ok(doc.offset(row - 1, byte).map(|p| doc.position(p).1))
        })?,
    )?;
    lent.set(
        "source_offset",
        lua.create_function(|_, (index, row, byte): (AnyUserData, usize, usize)| {
            let source = index.borrow::<Index>()?;
            source
                .0
                .checked_offset(row - 1, byte)
                .ok_or_else(|| mlua::Error::runtime("invalid grapheme position"))
        })?,
    )?;
    lent.set(
        "source_input",
        lua.create_function(
            move |lua, (index, state, keys): (AnyUserData, Table, mlua::Value)| {
                let Some(grammar) = grammar.upgrade() else {
                    return Ok(None);
                };
                input(lua, &grammar, &index.borrow::<Index>()?.0, state, keys)
            },
        )?,
    )?;
    lent.set(
        "source_copy",
        lua.create_function(|_, (index, state): (AnyUserData, Table)| {
            let source = index.borrow::<Index>()?;
            let doc = &source.0;
            let Some(at) = endpoint(doc, &state, "cursor")? else {
                return Ok(None);
            };
            Ok(selection(doc, &state, at)?.map(|s| doc.copy(&s)))
        })?,
    )?;
    lent.set(
        "source_paint",
        lua.create_function(
            |lua, (index, state, row, focused): (AnyUserData, Table, usize, bool)| {
                let source = index.borrow::<Index>()?;
                let doc = &source.0;
                let Some(at) = endpoint(doc, &state, "cursor")? else {
                    return Ok(None);
                };
                let sel = selection(doc, &state, at)?;
                let show = focused && (state.get::<bool>("column")? || sel.is_some());
                let (cursor, marked) = doc.paint(row - 1, show.then_some(at), sel.as_ref());
                let t = lua.create_table()?;
                if let Some(c) = cursor {
                    t.set("cursor", c.start)?;
                    t.set("cursor_end", c.end)?
                }
                if let Some(m) = marked {
                    t.set("start", m.start)?;
                    t.set("end", m.end)?
                }
                Ok(Some(t))
            },
        )?,
    )?;
    Ok(())
}
