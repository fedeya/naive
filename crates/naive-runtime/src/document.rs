use crate::modal::Grammar;
use mlua::{AnyUserData, Error, Function, Lua, Result, Table, UserData, Value};
use naive_client::modal::{Mode, Op, Shape, Target};
use naive_client::{App, ItemId, PanelId};
use naive_ui::vim::{Cursor, Selection, Source, document::Document, search::Pattern};
use naive_ui::{Bounds, DocumentGutter, DocumentRow, DocumentView, Line, SourceRow};
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use naive_ui::{Span, TextAction};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
pub(crate) mod layout;
mod reader;
mod store;
pub(crate) mod stream;
mod table;
use reader::Reader;
use store::Store;

pub(crate) struct Resolved(pub naive_client::ModalAction);
impl UserData for Resolved {}

pub(crate) fn name(shape: Shape) -> &'static str {
    match shape {
        Shape::Character => "character",
        Shape::Line => "line",
        Shape::Block => "block",
    }
}

fn input(lua: &Lua, grammar: &Grammar, reader: &Reader, keys: Value) -> Result<Option<Table>> {
    let doc = &reader.layout.source;
    let Some(at) = reader.cursor() else {
        return Ok(None);
    };
    let mut anchor = reader.anchor();
    let mut shape = reader.selection(at).map(|s| s.shape);
    let mode = shape.map_or(Mode::Normal, Mode::Visual);
    let resolved;
    let parsed;
    let cmd = match &keys {
        mlua::Value::UserData(data) => {
            resolved = data.borrow::<Resolved>()?;
            &resolved.0
        }
        mlua::Value::String(keys) => {
            let Some(cmd) = grammar.reader_command(&keys.to_str()?, mode)? else {
                return Ok(None);
            };
            parsed = cmd;
            &parsed
        }
        _ => return Ok(None),
    };
    let mut c = Cursor {
        at,
        layout: None,
        display_row: reader.state.cursor.as_ref().map(|p| p.row),
        goal: reader.state.goal,
        find: reader.state.find,
        page: (cmd.action == Op::Move).then_some(reader.height),
    };
    let out = lua.create_table()?;
    out.set("register", cmd.register.map(|ch| ch.to_string()))?;
    let vertical = cmd.action == Op::Move
        && match &cmd.target {
            Target::Span { shape, .. } => *shape == Shape::Line,
            target => match target.primitive() {
                "last" => cmd.count == 0,
                name => name.ends_with("down"),
            },
        };
    let position = |p, hint: Option<usize>| -> Result<Table> {
        let (row, byte) = doc.position(p);
        let t = lua.create_table()?;
        let row = hint
            .filter(|&i| {
                doc.line_number(i) == doc.line_number(row)
                    && reader.layout.row(i).1.row_index.is_some()
            })
            .unwrap_or(row);
        t.set("index", row + 1)?;
        t.set("byte", byte)?;
        Ok(t)
    };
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
        Op::Move
            if cmd.target.primitive() == "last"
                && cmd.count == 0
                && anchor.is_none()
                && reader.tails() =>
        {
            out.set("follow", true)?;
            return Ok(Some(out));
        }
        Op::Move | Op::Select | Op::Yank | Op::Operator => {
            let range = if cmd.action == Op::Yank && shape.is_some() {
                reader.selection(at)
            } else {
                doc.resolve(&mut c, cmd)
            };
            if let Some(range) = range {
                let first = doc.segment(doc.position(at.min(range.span.start)).0).0;
                let last = doc
                    .segment(doc.position(at.max(range.span.end).max(c.at)).0)
                    .0;
                let backwards = c.at < at || range.span.start < at;
                let parts = &reader.layout.parts[first..=last];
                let page = if backwards {
                    parts.iter().rev().find(|p| p.item.deferred > 0)
                } else {
                    parts.iter().find(|p| p.item.deferred > 0)
                };
                if let Some(page) = page {
                    if matches!(cmd.target, Target::Span { .. }) {
                        return Ok(None);
                    }
                    out.set("load", &*page.item.id)?;
                    out.set("backward", backwards)?;
                    out.set(
                        "pages",
                        if matches!(cmd.target.primitive(), "first" | "last") && cmd.count == 0 {
                            page.item.deferred
                        } else {
                            1
                        },
                    )?;
                    return Ok(Some(out));
                }
                if cmd.action == Op::Select {
                    anchor = Some(doc.normal(range.span.start));
                    shape = Some(range.shape);
                } else if matches!(cmd.action, Op::Yank | Op::Operator) {
                    if shape.is_none() && range.is_empty() && range.shape == Shape::Character {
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
                let target = cmd.target.primitive();
                if cmd.action == Op::Move {
                    let logical = matches!(target, "first" | "last" | "up" | "down");
                    if logical {
                        c.display_row = None;
                    }
                    if logical || matches!(target, "row_up" | "row_down") {
                        out.set("reveal_line", true)?;
                    }
                    let row = c.display_row.unwrap_or_else(|| doc.position(c.at).0);
                    let advanced = c.at > at
                        || c.display_row.is_some_and(|r| {
                            reader.state.cursor.as_ref().is_some_and(|p| r > p.row)
                        });
                    if vertical && advanced && reader.resumes() && doc.last_stop(row, reader.height)
                    {
                        out.set("follow", true)?;
                    }
                }
                out.set("target", target)?;
            } else {
                if cmd.argument.is_some()
                    && let Some((dir, arg)) = c.find
                {
                    out.set("find", format!("{dir}{arg}"))?;
                    return Ok(Some(out));
                }
                let reveal_top = cmd.action == Op::Move
                    && matches!(
                        cmd.target.primitive(),
                        "up" | "row_up" | "page_up" | "half_page_up" | "first"
                    )
                    && reader.top.as_ref().is_some_and(|t| t.row > 0)
                    && {
                        let row = c.display_row.unwrap_or_else(|| doc.position(at).0);
                        row < reader.height && (0..row).all(|r| !reader.layout.holds(r))
                    };
                if !reveal_top {
                    if !vertical || !reader.resumes() {
                        return Ok(None);
                    }
                    out.set("follow", true)?;
                    out.set("blocked", true)?;
                }
                c.goal = reader.state.goal;
            }
        }
        _ => return Ok(None),
    }
    let old_anchor = reader.state.anchor.as_ref().map(|p| p.row);
    let old_cursor = reader.state.cursor.as_ref().map(|p| p.row);
    let (cursor_row, anchor_row) = if cmd.action == Op::Swap {
        (old_anchor, old_cursor)
    } else {
        (c.display_row, old_anchor.or(old_cursor))
    };
    out.set("cursor", position(c.at, cursor_row)?)?;
    out.set(
        "anchor",
        anchor.map(|p| position(p, anchor_row)).transpose()?,
    )?;
    out.set("shape", shape.map(name))?;
    out.set("find", c.find.map(|(a, b)| format!("{a}{b}")))?;
    if let Some((display, goal)) = c.goal {
        out.set("goal", goal)?;
        out.set("display", display)?;
    }
    Ok(Some(out))
}

pub fn install(lua: &Lua, lent: &Table, grammar: Rc<Grammar>) -> Result<()> {
    stream::install(lua, lent)?;
    lent.set("prepare_item", lua.create_function(store::prepare_item)?)?;
    lent.set("reader_keys", grammar.reader_keys())?;
    let grammar = Rc::downgrade(&grammar);

    lent.set(
        "document_store",
        lua.create_function(|_, ()| Ok(Store::default()))?,
    )?;
    let serial = std::cell::Cell::new(1i64);
    lent.set(
        "mount_reader",
        lua.create_function(
            move |_, (store, old, opts): (AnyUserData, Option<AnyUserData>, Table)| {
                let old = old.as_ref().map(|o| o.borrow::<Reader>()).transpose()?;
                let store = store.borrow::<Store>()?;
                let next = Reader::mount(&store, old.as_deref(), opts, serial.get())?;
                if next.layout.token == serial.get() {
                    serial.set(serial.get() + 1 + next.layout.source.rows() as i64)
                }
                Ok(next)
            },
        )?,
    )?;
    lent.set(
        "source_input",
        lua.create_function(move |lua, (r, keys): (AnyUserData, Value)| {
            let Some(grammar) = grammar.upgrade() else {
                return Ok(None);
            };
            let reader = r.borrow::<Reader>()?;
            input(lua, &grammar, &reader, keys)
        })?,
    )?;
    Ok(())
}

pub(crate) struct Mount {
    pub key: String,
    pub node: Table,
    pub owner: Option<PanelId>,
    pub cell: Option<(u16, u16)>,
    pub frame: Table,
    pub reading: Option<(naive_client::SessionId, Option<naive_client::Anchor>)>,
}

struct Gutter {
    column: u16,
    width: u16,
    render: Function,
}

impl Mount {
    pub fn inner_width(&self, area: Bounds) -> Result<u16> {
        Ok(self.inner(area)?.0.width)
    }

    fn inner(&self, mut area: Bounds) -> Result<(Bounds, Vec<Gutter>)> {
        let origin = area.x;
        let margin = self
            .node
            .get::<Option<u16>>("margin")?
            .unwrap_or_default()
            .min(area.width.saturating_sub(1) / 2);
        area.x += margin;
        area.width -= 2 * margin;
        let mut gutters = Vec::new();
        if let Some(specs) = self.node.get::<Option<Table>>("gutters")? {
            for spec in specs.sequence_values::<Table>() {
                let spec = spec?;
                let width = spec.get::<u16>("width")?.min(area.width.saturating_sub(1));
                let render = spec.get::<Function>("render")?;
                area.width -= width;
                let column = match spec.get::<String>("side")?.as_str() {
                    "left" => {
                        let start = area.x - origin;
                        area.x += width;
                        start
                    }
                    "right" => area.x - origin + area.width,
                    _ => return Err(Error::runtime("expected gutter side 'left' or 'right'")),
                };
                if width > 0 {
                    gutters.push(Gutter {
                        column,
                        width,
                        render,
                    });
                }
            }
        }
        Ok((area, gutters))
    }

    pub fn drag(
        &self,
        lua: &Lua,
        range: &naive_client::DocumentSelection,
    ) -> Result<Option<(Function, Table)>> {
        if self.frame.get::<i64>("generation")? != range.generation
            || !self.frame.get::<Function>("valid")?.call::<bool>(())?
        {
            return Ok(None);
        }
        let native = self.frame.get::<AnyUserData>("native")?;
        let reader = native.borrow::<Reader>()?;
        let layout = &reader.layout;
        if layout.revision != range.revision {
            return Ok(None);
        }
        let resolve = |p: &naive_client::DocumentPoint| {
            let strip = p.row_index.unwrap_or(1).checked_sub(1)?;
            let point = layout.locate(&p.item, &p.line, p.byte, strip)?;
            if point.byte != p.byte || layout.row(point.row).1.row_index != p.row_index {
                return None;
            }
            let offset = layout.source.checked_offset(point.row, point.byte)?;
            Some((point, offset))
        };
        let (Some((anchor, a)), Some((cursor, b))) =
            (resolve(&range.anchor), resolve(&range.cursor))
        else {
            return Ok(None);
        };
        let selection = layout.source.visual(a, b, Shape::Character);
        let motion = lua.create_table()?;
        motion.set("anchor", layout.point(lua, &anchor)?)?;
        motion.set("cursor", layout.point(lua, &cursor)?)?;
        motion.set("shape", name(selection.shape))?;
        motion.set("text", layout.source.copy(&selection))?;
        Ok(Some((self.frame.get("drag")?, motion)))
    }

    /// Whether a click moves the focus to this document.
    pub fn takes_clicks(&self) -> bool {
        self.frame.get("focus_on_click").unwrap_or_default()
    }

    pub fn action(&self, key: &ItemId, keys: Option<&str>) -> Option<(Function, Option<Table>)> {
        let ItemId::Integer(id) = key else {
            return None;
        };
        let native = self.frame.get::<AnyUserData>("native").ok()?;
        let index = native.borrow::<Reader>().ok()?.layout.index(*id)?;
        let row = self
            .frame
            .get::<Function>("row")
            .ok()?
            .call::<Table>(index + 1)
            .ok()?;
        let callback = match keys {
            None | Some("<CR>") => self.frame.get("activate").ok()?,
            Some(keys) => self
                .frame
                .get::<Function>("input")
                .ok()?
                .bind(keys.to_owned())
                .ok()?,
        };
        Some((callback, Some(row)))
    }

    pub fn render(
        &mut self,
        lua: &Lua,
        app: &mut App,
        id: PanelId,
        bounds: Bounds,
    ) -> Result<DocumentView> {
        let outer = bounds;
        let (bounds, columns) = self.inner(outer)?;
        let left_inset = bounds.x - outer.x;
        let right_inset = outer.width - left_inset - bounds.width;
        let opts = lua.create_table()?;
        self.reading = None;
        let position = self.node.get::<Option<Function>>("position")?;
        let session = app.window_session(id).map(|s| s.id);
        if position.is_some()
            && let Some(session) = session
            && let Some(a) = app.view_anchor(id, session)
        {
            let saved = lua.create_table()?;
            saved.set("turn", a.turn + 1)?;
            saved.set("item", a.item)?;
            saved.set("offset", if a.is_text() { a.offset } else { 0 })?;
            opts.set("saved", saved)?;
        }
        opts.set("x", bounds.x)?;
        opts.set("y", bounds.y)?;
        opts.set("width", bounds.width)?;
        opts.set("height", bounds.height)?;
        let show = app.panel() == id;
        opts.set("focused", show)?;
        if let Some(state) = app.panels.get(id).and_then(|p| p.list()) {
            if let Some(ItemId::Integer(i)) = state.cursor {
                opts.set("cursor", i)?
            }
            if let Some(ItemId::Integer(i)) = state.anchor {
                opts.set("anchor", i)?
            }
            opts.set("wheel", state.wheel)?;
        }
        let cell = if let Some((w, h)) = self.cell {
            let t = lua.create_table()?;
            t.set("width", w)?;
            t.set("height", h)?;
            Some(t)
        } else {
            None
        };
        opts.set("cell", cell.as_ref())?;
        self.frame = self.node.get::<Function>("_mount")?.call((
            &self.node,
            self.owner.map(PanelId::get),
            self.key.as_str(),
            opts,
        ))?;
        let native = self.frame.get::<AnyUserData>("native")?;
        let reader = native.borrow::<Reader>()?;
        let layout = &reader.layout;
        let doc = &layout.source;
        let generation = self.frame.get("generation")?;
        app.panels.document(
            id,
            generation,
            reader
                .state
                .cursor
                .as_ref()
                .map(|p| ItemId::Integer(layout.key(p.row))),
            reader
                .state
                .anchor
                .as_ref()
                .map(|p| ItemId::Integer(layout.key(p.row))),
            reader.state.shape.unwrap_or_default(),
        );
        let cursorline = match self.node.get::<Value>("cursorline")? {
            Value::Nil | Value::Boolean(false) => None,
            Value::Boolean(true) => Some("cursorline".to_owned()),
            Value::String(style) => Some(style.to_string_lossy()),
            _ => {
                return Err(Error::runtime(
                    "expected a boolean or highlight name for cursorline",
                ));
            }
        }
        .filter(|_| show);
        let drag_id = self.frame.get("drag_id")?;
        let mut view = DocumentView {
            background: self.node.get("background")?,
            left_inset,
            right_inset,
            top: reader.top.as_ref().map_or(0, |p| p.row),
            following: self.frame.get::<Table>("reader")?.get("follow")?,
            drag_id,
            generation,
            searching: reader.searching(),
            selected: None,
            rows: vec![],
            redraw_after: None,
        };
        let Some(at) = reader.cursor() else {
            return Ok(view);
        };
        let top = reader.top.as_ref().map_or(0, |p| p.row);
        if let (Some(f), Some(session)) = (position, session)
            && !self.frame.get::<bool>("restoring")?
        {
            let (segment, base, _) = doc.segment(top);
            let part = &layout.parts[segment];
            let byte = part
                .source
                .offset(top - base, layout.start(top).byte)
                .unwrap_or_default();
            if let Some(point) = f.call::<Option<Table>>((&*part.item.id, byte))? {
                let anchor = if view.following {
                    None
                } else {
                    Some(naive_client::Anchor {
                        turn: point.get::<usize>("turn")?.saturating_sub(1),
                        item: point.get("item")?,
                        offset: point.get("offset")?,
                    })
                };
                if app.view_anchor(id, session) != anchor {
                    self.reading = Some((session, anchor));
                }
            }
        }
        let current = reader.state.cursor.as_ref().map_or(0, |p| p.row);
        let band = cursorline.as_ref().map(|_| layout.cursor_rows(current));
        let height = bounds.height as usize;
        let key = |i: usize| ItemId::Integer(layout.key(i.min(doc.rows() - 1)));
        app.panels
            .place_cursor(id, key(current), current, current.saturating_sub(top));
        view.selected = Some(key(current));
        let sel = reader.selection(at);
        struct DecorationLayer {
            table: Table,
            render: Function,
            failed: bool,
        }
        let decorate = self.frame.get::<Option<Function>>("decorate")?;
        let mut layers = Vec::new();
        if let Some(list) = self.frame.get::<Option<Table>>("decorations")? {
            for entry in list.sequence_values::<Table>() {
                let table = entry?;
                if !table.raw_get::<bool>("failed")? {
                    let render: Function = table.raw_get("render")?;
                    layers.push(DecorationLayer {
                        table,
                        render,
                        failed: false,
                    });
                }
            }
        }
        let on_error = if layers.is_empty() {
            None
        } else {
            self.frame.get::<Option<Function>>("decoration_error")?
        };
        for i in top..(top + height).min(doc.rows()) {
            let (segment, base, first_line) = doc.segment(i);
            let p = &layout.parts[segment];
            let r = &p.rows[i - base];
            let mut line = Line {
                spans: r.spans.clone(),
                graphics: vec![],
                background: None,
            };
            let offset = i - base;
            let virtual_line = p.virtual_line(offset);
            if let Some((spans, _)) = virtual_line {
                line.spans.extend_from_slice(spans);
            }
            let mut extend = 0;
            let mut gutters = Vec::with_capacity(columns.len());
            let gap = usize::from(p.item.gap);
            let content_start = gap + usize::from(p.item.padding_top);
            let content_end = p.rows.len() - usize::from(p.item.padding_bottom);
            if offset >= gap && (decorate.is_some() || !layers.is_empty() || !columns.is_empty()) {
                let pos = layout.point(lua, &layout.start(i))?;
                pos.raw_set("folded", p.folded)?;
                pos.raw_set("first", offset == gap)?;
                pos.raw_set("last", offset + 1 == p.rows.len())?;
                pos.raw_set(
                    "wrapped",
                    offset > p.item.leading_rows()
                        && offset < p.rows.len() - p.item.trailing_rows()
                        && r.row_index.is_none()
                        && p.rows[offset - 1].line == r.line,
                )?;
                if offset < content_start {
                    pos.raw_set("padding", "top")?;
                } else if offset >= content_end {
                    pos.raw_set("padding", "bottom")?;
                } else if virtual_line.is_some() {
                    pos.raw_set(
                        "virtual",
                        if offset < p.content().start {
                            "above"
                        } else {
                            "below"
                        },
                    )?;
                }
                for gutter in &columns {
                    if let Some(spans) =
                        gutter
                            .render
                            .call::<Option<Table>>((&pos, gutter.width, bounds.width))?
                    {
                        gutters.push(DocumentGutter {
                            column: gutter.column,
                            width: gutter.width,
                            spans: store::decoration(Some(spans))?.into_boxed_slice(),
                        });
                    }
                }
                let mut style = store::RowDecoration::default();
                let mut has_style = false;
                if let Some(f) = &decorate
                    && let Some(returned) =
                        f.call::<Option<Table>>((&pos, bounds.width, cell.as_ref()))?
                {
                    style = store::RowDecoration::parse(&returned)?;
                    has_style = true;
                }
                for layer in &mut layers {
                    if layer.failed {
                        continue;
                    }
                    let next = layer
                        .render
                        .call::<Value>((&pos, bounds.width, cell.as_ref()))
                        .and_then(|value| match value {
                            Value::Nil => Ok(None),
                            Value::Table(returned) => {
                                store::RowDecoration::parse(&returned).map(Some)
                            }
                            _ => Err(Error::runtime("expected a decoration or nil")),
                        });
                    match next {
                        Ok(Some(extra)) => {
                            style.merge(extra);
                            has_style = true;
                        }
                        Ok(None) => {}
                        Err(err) => {
                            layer.failed = true;
                            if let Some(report) = &on_error {
                                report.call::<()>((&layer.table, err.to_string()))?;
                            }
                        }
                    }
                }
                if has_style {
                    let final_wrap =
                        i + 1 == doc.rows() || doc.line_number(i + 1) != doc.line_number(i);
                    extend = style.apply(
                        &mut line,
                        bounds.width,
                        final_wrap,
                        left_inset.max(right_inset),
                        &mut view.redraw_after,
                    );
                }
            }
            let source_line = &p.item.lines[r.line];
            let mut background_start = 0;
            if line.background.is_none() && (content_start..content_end).contains(&offset) {
                line.background.clone_from(&source_line.background);
                background_start = r.background_start.min(bounds.width.into()) as u16;
            }
            if band.as_ref().is_some_and(|rows| rows.contains(&i)) {
                background_start = 0;
                line.background.clone_from(&cursorline)
            }
            let matches = reader
                .highlight
                .as_ref()
                .map_or_else(Vec::new, |h| h.columns(doc, i, at));
            let intervals = p.source.mapped_cells(i - base);
            let (cursor, marked, selected_bytes) = if let Some(cells) = intervals {
                let cursor = (show && current == i).then(|| {
                    let byte = at - doc.line_start(at);
                    cells
                        .iter()
                        .find(|(cols, b)| {
                            !cols.is_empty() && (b.start == byte || b.contains(&byte))
                        })
                        .map_or_else(
                            || r.fallback_column..r.fallback_column + 1,
                            |(cols, _)| cols.clone(),
                        )
                });
                (
                    cursor,
                    None,
                    sel.as_ref().and_then(|s| doc.selected_bytes(i, s)),
                )
            } else {
                let (cursor, marked) = doc.paint(i, show.then_some(at), sel.as_ref());
                (cursor, marked, None)
            };
            let cursor = if r.row_index.is_some() {
                (show && i == current).then_some(0..1)
            } else {
                cursor
            };
            let x = |n: usize| (n + r.indent).min(bounds.width as usize) as u16;
            let shift = |range: std::ops::Range<usize>| x(range.start)..x(range.end);
            let cells = if let Some(cells) = intervals {
                if cells.iter().any(|(c, _)| c.end > bounds.width as usize) {
                    cells
                        .iter()
                        .map(|(c, b)| {
                            (
                                c.start.min(bounds.width as usize)
                                    ..c.end.min(bounds.width as usize),
                                b.clone(),
                            )
                        })
                        .collect()
                } else {
                    Arc::clone(cells)
                }
            } else {
                let mut cells = p.source.cells(i - base);
                if cells.is_empty() && r.row_index.is_none() {
                    cells.push((0..1, r.byte..r.byte));
                }
                for (cols, _) in &mut cells {
                    *cols = x(cols.start) as usize..x(cols.end) as usize
                }
                cells.into()
            };
            let geometry = SourceRow {
                drag_id,
                number: first_line + r.line,
                mapped: intervals.is_some(),
                generation,
                revision: layout.revision,
                item: Arc::clone(&p.item.id),
                line: Arc::from(p.item.lines[r.line].id.as_str()),
                byte: r.byte,
                row_index: r.row_index,
                cells,
            };
            let mut underlines: Vec<_> = r
                .actions
                .iter()
                .filter(|a| a.underline)
                .map(|a| {
                    a.range.start.min(bounds.width as usize) as u16
                        ..a.range.end.min(bounds.width as usize) as u16
                })
                .collect();
            let actions = &source_line.actions;
            if !actions.is_empty() {
                for (cols, bytes) in geometry.cells.iter().filter(|(_, bytes)| !bytes.is_empty()) {
                    let j = actions.partition_point(|a| a.range.end <= bytes.start);
                    if actions
                        .get(j)
                        .is_some_and(|a| a.underline && a.range.contains(&bytes.start))
                    {
                        let start = cols.start as u16;
                        let end = cols.end as u16;
                        if let Some(last) = underlines.last_mut()
                            && last.end == start
                        {
                            last.end = end;
                        } else {
                            underlines.push(start..end);
                        }
                    }
                }
            }
            view.rows.push(DocumentRow {
                background_start,
                underlines,
                extend,
                gutters,
                key: key(i),
                line,
                geometry,
                matches: matches
                    .into_iter()
                    .map(|(cols, style)| (shift(cols), style))
                    .collect(),
                cursor: cursor.map(shift),
                selection: marked.map(shift),
                selected_bytes,
            });
        }
        Ok(view)
    }
}
