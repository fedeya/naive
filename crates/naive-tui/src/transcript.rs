//! Terminal rows are disposable. The client remembers a position inside an
//! item, so wrapping at a different width never changes what the user selected.
mod projection;
use projection::Projection;
use std::collections::{BTreeSet, HashMap};

use naive_client::{
    Anchor, App, Binding, Command, Item, ItemStatus, RunId, Session, SessionId, WindowId,
};
use naive_ui::{MessageStyle, TextFormat, TextRow, ToolBody, Workspace};
use ratatui::{
    Frame,
    layout::{Margin, Rect},
    style::Stylize,
    text::Line,
};
use tokio::time::Instant;
use unicode_width::UnicodeWidthStr;

use crate::{
    input::{Hits, Scroll, WHEEL, wheel_steps},
    palette::Palette,
};

#[derive(Default)]
pub struct Transcripts {
    layouts: HashMap<LayoutKey, (Layout, Projection)>,
    animation: Option<(RunId, Instant)>,
}

#[derive(Hash, PartialEq, Eq)]
struct LayoutKey {
    session: SessionId,
    width: u16,
    custom: Option<(WindowId, u64)>,
}

#[derive(Default)]
struct Layout {
    used: bool,
    // Loading history again invalidates finished turns too.
    history: u64,
    rows: Vec<Row>,
    // Finished turns form an immutable prefix at this width.
    finished: usize,
    prompt: Option<(ItemStatus, std::ops::Range<usize>)>,
    // Revision and row count per active item.
    active: Vec<(u64, usize)>,
    tools: BTreeSet<Anchor>,
    bodies: HashMap<Anchor, Body>,
}

struct Row {
    anchor: Anchor,
    line: TextRow,
    part: Part,
}

enum Part {
    Fold,
    Tool,
    Output { last: bool },
    Gap,
    Padding,
    First,
    Continued,
}

impl Row {
    fn plain(anchor: Anchor, text: String) -> Self {
        Self {
            anchor,
            line: TextRow::plain(anchor.offset, text),
            part: Part::Tool,
        }
    }
}

/// Place formatted text inside an item.
fn body(at: Anchor, lines: Vec<TextRow>) -> impl Iterator<Item = Row> {
    lines.into_iter().map(move |line| Row {
        anchor: Anchor {
            offset: line.offset,
            ..at
        },
        line,
        part: Part::Tool,
    })
}

fn output(at: Anchor, format: ToolBody, text: &str, width: usize, preview: bool) -> Vec<Row> {
    let framed = width >= 10 && !matches!(format, ToolBody::Text(_));
    let width = if framed { width - 3 } else { width };
    let lines = format.rows(text, width);
    let skip = if preview {
        lines.len().saturating_sub(2)
    } else {
        0
    };
    let mut rows: Vec<_> = body(at, lines).skip(skip).collect();
    if framed {
        let count = rows.len();
        for (index, row) in rows.iter_mut().enumerate() {
            row.part = Part::Output {
                last: index + 1 == count,
            };
        }
    }
    rows
}

impl Layout {
    fn refresh(&mut self, session: &Session, width: u16, ui: &impl Workspace) {
        if self.history != session.history_revision {
            *self = Self {
                history: session.history_revision,
                ..Self::default()
            };
        }
        self.used = true;
        for (turn_index, turn) in session.turns.iter().enumerate().skip(self.finished) {
            if let Some((status, range)) = &self.prompt
                && *status != turn.prompt_status
            {
                self.rows.truncate(range.start);
                self.active.clear();
                self.prompt = None;
            }
            let (_, range) = self.prompt.get_or_insert_with(|| {
                let start = self.rows.len();
                let anchor = Anchor {
                    turn: turn_index,
                    item: 0,
                    offset: 0,
                };
                let gap = trailing_gap(&self.rows);
                message(
                    &mut self.rows,
                    anchor,
                    Some(turn.prompt_status),
                    &turn.prompt,
                    gap,
                    width,
                    ui,
                );
                (turn.prompt_status, start..self.rows.len())
            });
            let mut start = range.end;
            for (index, item) in turn.items.iter().enumerate() {
                let anchor = Anchor {
                    turn: turn_index,
                    item: index + 1,
                    offset: 0,
                };
                if item.is_foldable() && self.active.get(index).is_none_or(|v| v.0 != item.revision)
                {
                    self.tools.insert(anchor);
                }
                if index == self.active.len() {
                    let gap = trailing_gap(&self.rows);
                    append_item(&mut self.rows, anchor, item, gap, width, ui);
                    self.active.push((item.revision, self.rows.len() - start));
                } else if self.active[index].0 != item.revision {
                    let mut replacement = Vec::new();
                    let gap = trailing_gap(&self.rows[..start]);
                    append_item(&mut replacement, anchor, item, gap, width, ui);
                    let end = start + self.active[index].1;
                    self.active[index] = (item.revision, replacement.len());
                    self.rows.splice(start..end, replacement);
                }
                start += self.active[index].1;
            }
            if !turn.active() {
                self.finished += 1;
                self.prompt = None;
                self.active.clear();
            }
        }
    }
}

fn trailing_gap(rows: &[Row]) -> usize {
    if rows.is_empty() {
        return usize::MAX; // No leading gap before the first block.
    }
    rows.iter()
        .rev()
        .take_while(|r| matches!(r.part, Part::Gap))
        .count()
}

// Measure and paint with the same insets. On narrow splits, drop the prefix
// before letting the decorations consume the last content cell.
struct Geometry {
    margin: u16,
    padding: u16,
    prefix: u16,
    width: u16,
}

impl Geometry {
    fn new(style: &MessageStyle, width: u16) -> Self {
        let margin = u16::from(style.margin).min(width.saturating_sub(1) / 2);
        let width = width - margin * 2;
        let padding = u16::from(style.padding).min(width.saturating_sub(1) / 2);
        let width = width - padding * 2;
        let prefix = style.prefix.text.width();
        let prefix = if prefix < usize::from(width) {
            prefix as u16
        } else {
            0
        };
        Self {
            margin,
            padding,
            prefix,
            width: width - prefix,
        }
    }
}

fn message(
    rows: &mut Vec<Row>,
    anchor: Anchor,
    prompt: Option<ItemStatus>,
    text: &str,
    gap: usize,
    width: u16,
    ui: &impl Workspace,
) {
    let theme = ui.theme();
    let (kind, style) = if prompt.is_some() {
        ("prompt", &theme.prompt)
    } else {
        ("message", &theme.message)
    };
    let geometry = Geometry::new(style, width);
    let lines = ui
        .transcript_format(kind)
        .message_rows(text, geometry.width.into());
    let blank = |offset, part| Row {
        anchor: Anchor { offset, ..anchor },
        line: TextRow::plain(offset, String::new()),
        part,
    };
    let before = usize::from(style.before).saturating_sub(gap);
    let start = before + usize::from(style.top);
    rows.extend((0..before).map(|n| blank(n, Part::Gap)));
    rows.extend((before..start).map(|n| blank(n, Part::Padding)));
    // Offset zero always starts the block. Retain byte positions within the
    // message so a resize can find the same text after wrapping.
    for (i, mut row) in body(anchor, lines).enumerate() {
        row.anchor.offset = if start == 0 && i == 0 {
            0
        } else {
            row.anchor.offset + start.saturating_sub(1)
        };
        row.part = if i == 0 { Part::First } else { Part::Continued };
        rows.push(row);
    }
    let end = rows.last().unwrap().anchor.offset + 1;
    let delivery = match prompt {
        Some(ItemStatus::Running) => Some("Sending…"),
        Some(ItemStatus::Failed | ItemStatus::Declined) => Some("Send failed"),
        Some(ItemStatus::Interrupted) => Some("Not confirmed"),
        _ => None,
    };
    let mut padding = end;
    if let Some(label) = delivery {
        let mut row = blank(end, Part::Padding);
        row.line = TextRow::muted(end, label.into());
        rows.push(row);
        padding += 1;
    }
    let after = (end + usize::from(style.bottom)).max(padding);
    rows.extend((padding..after).map(|n| blank(n, Part::Padding)));
    rows.extend((after..after + usize::from(style.after)).map(|n| blank(n, Part::Gap)));
}

/// Enough of a pending change to judge it without expanding the item.
const DIFF_PREVIEW: usize = 16;

// Cache a plain fallback and a bounded preview. Lua only styles visible headers.
fn append_item(
    rows: &mut Vec<Row>,
    anchor: Anchor,
    item: &Item,
    gap: usize,
    width: u16,
    ui: &impl Workspace,
) {
    if !item.info.is_tool() {
        let prompt = (item.info.kind == "prompt").then_some(item.info.status);
        message(rows, anchor, prompt, &item.text, gap, width, ui);
        return;
    }
    let width = usize::from(width - 2 * gutter(&ui.theme(), width));
    let format = ui.transcript_format(&item.info.kind);
    let (icon, status) = match item.info.status {
        ItemStatus::Running => ("●", " · running"),
        ItemStatus::Completed => ("✓", ""),
        ItemStatus::Failed => ("!", " · failed"),
        ItemStatus::Declined => ("!", " · declined"),
        ItemStatus::Interrupted => ("■", " · interrupted"),
    };
    let exit = item
        .info
        .data
        .get("exit_code")
        .and_then(|v| v.as_i64())
        .filter(|&code| code != 0)
        .map(|code| format!(" · exit {code}"))
        .unwrap_or_default();
    let title = single_line(&item.info.title, width);
    rows.push(Row::plain(anchor, format!("{icon} {title}{status}{exit}")));
    if format == TextFormat::Diff && item.info.status == ItemStatus::Running {
        if item.text.is_empty() {
            return;
        }
        let mut diff: Vec<_> = body(anchor, format.rows(&item.text, width)).collect();
        let hidden = diff.len().saturating_sub(DIFF_PREVIEW);
        if hidden > 1 {
            diff.truncate(DIFF_PREVIEW);
            let offset = diff.last().map_or(1, |row| row.anchor.offset + 1);
            diff.push(Row {
                anchor: Anchor { offset, ..anchor },
                line: TextRow::muted(offset, format!("… {hidden} more lines")),
                part: Part::Tool,
            });
        }
        rows.extend(diff);
    } else if matches!(
        item.info.status,
        ItemStatus::Running | ItemStatus::Failed | ItemStatus::Interrupted
    ) {
        let text = &item.text;
        let start = text.ceil_char_boundary(text.len().saturating_sub(1024));
        let tail = text[start..].trim_end();
        if tail.is_empty() {
            return;
        }
        if item.info.kind == "thinking" {
            // Follow the last two wrapped rows even in a long paragraph.
            let preview = TextFormat::Plain.rows(tail, width.saturating_sub(2));
            let skip = preview.len().saturating_sub(2);
            for row in preview.into_iter().skip(skip) {
                let offset = start + row.offset;
                rows.push(Row {
                    anchor: Anchor { offset, ..anchor },
                    line: TextRow::muted(offset, format!("  {}", row.text)),
                    part: Part::Tool,
                });
            }
            return;
        }
        let formatter = ui.transcript_body(item, false, width);
        if !matches!(formatter, ToolBody::Text(TextFormat::Plain)) {
            for mut row in output(anchor, formatter, tail, width, true) {
                row.anchor.offset += start;
                rows.push(row);
            }
            return;
        }
        let from = tail.rmatch_indices('\n').nth(1).map_or(0, |(i, _)| i + 1);
        let mut offset = 1 + start + from;
        for line in tail[from..].split('\n') {
            if !line.is_empty() {
                rows.push(Row::plain(
                    Anchor { offset, ..anchor },
                    format!("  {}", single_line(line, width)),
                ));
            }
            offset += line.len() + 1;
        }
    }
}

fn single_line(text: &str, width: usize) -> String {
    text.chars()
        .take(width.saturating_mul(4))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

#[derive(Default)]
struct Body {
    used: bool,
    revision: u64,
    rows: Vec<Row>,
}

// A split borrows slices of the compact layout, substituting expanded bodies
// for their short previews. Only the splice points are specific to this view.
#[derive(Default)]
struct Rows<'a> {
    chunks: Vec<(usize, &'a [Row])>,
    len: usize,
}

impl<'a> Rows<'a> {
    fn push(&mut self, rows: &'a [Row]) {
        if !rows.is_empty() {
            self.chunks.push((self.len, rows));
            self.len += rows.len();
        }
    }

    fn get(&self, index: usize) -> &Row {
        let (start, chunk) = self.chunks[self.chunks.partition_point(|(i, _)| *i <= index) - 1];
        &chunk[index - start]
    }

    // Every block has at least one content row after its optional spacing.
    fn first_content(&self, mut index: usize) -> usize {
        while matches!(self.get(index).part, Part::Padding | Part::Gap) {
            index += 1;
        }
        index
    }

    fn position(&self, at: Anchor) -> usize {
        let index = self
            .chunks
            .partition_point(|(_, rows)| rows[0].anchor <= at);
        let (start, chunk) = self.chunks[index.saturating_sub(1)];
        start + chunk.partition_point(|r| r.anchor <= at).saturating_sub(1)
    }
}

impl Layout {
    // Keep the gap cached for the next block, but don't draw it above the composer.
    fn visible_rows(&self) -> &[Row] {
        let end = self.rows.len().saturating_sub(trailing_gap(&self.rows));
        &self.rows[..end]
    }

    fn project(
        &mut self,
        session: &Session,
        width: usize,
        expanded: &BTreeSet<Anchor>,
        ui: &impl Workspace,
        projection: &Projection,
    ) -> (Rows<'_>, &BTreeSet<Anchor>) {
        for &header in expanded {
            let item = &session.turns[header.turn].items[projection.source(header).item - 1];
            let cached = self.bodies.entry(header).or_default();
            cached.used = true;
            if cached.revision != item.revision {
                let value = item.text.strip_suffix('\n').unwrap_or(&item.text);
                let text = if value.is_empty() { "No output" } else { value };
                let format = ui.transcript_body(item, true, width);
                cached.rows = output(header, format, text, width, false);
                cached.revision = item.revision;
            }
        }
        let mut rows = Rows::default();
        let mut from = 0;
        for header in expanded {
            let after = self.rows.partition_point(|r| r.anchor <= *header);
            rows.push(&self.rows[from..after]);
            rows.push(&self.bodies[header].rows);
            from = after
                + self.rows[after..].partition_point(|r| {
                    r.anchor.turn == header.turn && r.anchor.item == header.item
                });
        }
        rows.push(&self.visible_rows()[from..]);
        (rows, &self.tools)
    }
}

fn gutter(theme: &naive_ui::Theme, width: u16) -> u16 {
    theme.gutter.min(width.saturating_sub(1) / 2)
}

impl Transcripts {
    // Use elapsed time so incoming tokens never speed up or postpone the spinner.
    pub fn spinner_frame(
        &mut self,
        run: RunId,
        spinner: &naive_ui::Spinner,
        hits: &mut Hits,
    ) -> usize {
        if spinner.frames.len() == 1 {
            return 0;
        }
        let now = Instant::now();
        let (active, start) = self.animation.get_or_insert((run, now));
        if *active != run {
            *active = run;
            *start = now;
        }
        let interval = spinner.interval.as_millis();
        let elapsed = (now - *start).as_millis();
        let remaining = interval - elapsed % interval;
        hits.redraw_at = Some(now + std::time::Duration::from_millis(remaining as u64));
        ((elapsed / interval) % spinner.frames.len() as u128) as usize
    }

    pub fn finish_frame(&mut self) {
        self.layouts.retain(|_, (layout, _)| {
            layout
                .bodies
                .retain(|_, body| std::mem::take(&mut body.used));
            std::mem::take(&mut layout.used)
        });
    }

    pub fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        app: &App,
        window: WindowId,
        hits: &mut Hits,
        ui: &impl Workspace,
    ) -> Option<Scroll> {
        // Reserve the gutter inside each split, outside the wrapped text.
        let outer = area;
        let palette = Palette(ui.theme());
        let theme = &palette.0;
        let area = outer.inner(Margin::new(gutter(theme, outer.width), 0));
        if area.is_empty() {
            return None;
        }
        let session = app.current()?;
        let state = app.panels.window(window);
        let empty = BTreeSet::new();
        let expanded = state.map_or(&empty, |v| &v.expanded);
        let custom = ui.transcript_view(window).map(|version| (window, version));
        let key = LayoutKey {
            session: session.id,
            width: outer.width,
            custom,
        };
        let (layout, projection) = self.layouts.entry(key).or_default();
        if !layout.used {
            if custom.is_some() {
                if layout.history != session.history_revision {
                    *layout = Layout {
                        history: session.history_revision,
                        ..Layout::default()
                    };
                    *projection = Projection::default();
                }
                projection.refresh(layout, session, window, outer.width, expanded, ui);
            } else {
                layout.refresh(session, outer.width, ui);
            }
        }
        if layout.visible_rows().is_empty() {
            return None;
        }
        let open: BTreeSet<_> = expanded
            .iter()
            .filter(|a| !a.is_display())
            .filter_map(|a| projection.slot(*a))
            .filter(|a| layout.tools.contains(a))
            .collect();
        let (rows, tools) = layout.project(session, area.width.into(), &open, ui, projection);
        let bottom = rows.len.saturating_sub(area.height.into());
        let position = app.view_anchor(window, session.id);
        let top = position.map_or(bottom, |p| {
            rows.position(projection.position(p)).min(bottom)
        });
        let first = rows.get(top).anchor;
        let last = rows
            .get((top + usize::from(area.height)).min(rows.len) - 1)
            .anchor;
        let header = |at: Anchor| Anchor { offset: 0, ..at };
        let page = usize::from(area.height);
        let block = |target: Anchor, toggle: bool| {
            let start = rows.position(target);
            let focus = rows.first_content(start);
            // A block can begin on screen while its first text is below it.
            let top = if start < top || focus >= top + page {
                rows.get(start.max((focus + 1).saturating_sub(page))).anchor
            } else {
                first
            };
            Command::Block {
                window,
                session: session.id,
                target: projection.source(target),
                toggle,
                top: projection.source(top),
            }
        };
        let read = |start: usize| Command::Read {
            window,
            session: session.id,
            anchor: (start < bottom).then(|| projection.source(rows.get(start).anchor)),
        };
        let scroll = Scroll {
            area: outer,
            up: read(top.saturating_sub(1)),
            down: read(top + 1),
            wheel_up: wheel_steps(area.height)
                .map(|n| read(top.saturating_sub(n * WHEEL)))
                .collect(),
            wheel_down: wheel_steps(area.height)
                .map(|n| read(top + n * WHEEL))
                .collect(),
            end: read(bottom),
        };
        if top > 0 {
            hits.transcript
                .push((window, Binding::ScrollUp, scroll.up.clone()));
        }
        if top < bottom {
            hits.transcript
                .push((window, Binding::ScrollDown, scroll.down.clone()));
        }
        for (binding, start) in [
            (Binding::PageUp, top.saturating_sub(page)),
            (Binding::PageDown, top + page),
        ] {
            hits.transcript.push((window, binding, read(start)));
        }

        let selected = state
            .and_then(|v| v.block)
            .and_then(|a| projection.slot(a))
            .filter(|a| *a >= header(first) && *a <= last)
            .unwrap_or_else(|| header(if position.is_none() { last } else { first }));
        // The row before the header and the row after the body belong to
        // adjacent blocks, regardless of wrapping or expanded tool output.
        let start = rows.position(selected);
        let end = rows.position(Anchor {
            offset: usize::MAX,
            ..selected
        });
        let highlight = rows.first_content(start);
        let previous = if highlight < top {
            Some(start)
        } else {
            start.checked_sub(1)
        };
        let next = (end + 1 < rows.len).then_some(end + 1);
        for (binding, index) in [
            (Binding::FirstBlock, Some(0)),
            (Binding::Up, previous),
            (Binding::Down, next),
        ] {
            let Some(index) = index else { continue };
            let target = header(rows.get(index).anchor);
            let command = if state.is_some() {
                block(target, false)
            } else {
                read(rows.position(target))
            };
            hits.transcript.push((window, binding, command));
        }
        for (index, rect) in area.rows().enumerate() {
            if top + index >= rows.len {
                break;
            }
            let row = rows.get(top + index);
            let label = row.line.text.as_str();
            let source = projection.source(row.anchor);
            let item = source
                .item
                .checked_sub(1)
                .and_then(|i| session.turns[source.turn].items.get(i));
            let mut content = rect;
            if let Part::Output { last } = row.part {
                let guide = if last { " ╰ " } else { " │ " };
                frame.render_widget(guide.fg(palette.fg("muted")), content);
                content.x += 3;
                content.width -= 3;
            } else if !matches!(row.part, Part::Tool | Part::Gap | Part::Fold) {
                let style = if item.is_none_or(|i| i.info.kind == "prompt") {
                    &theme.prompt
                } else {
                    &theme.message
                };
                let geometry = Geometry::new(style, outer.width);
                let band = Rect::new(outer.x, rect.y, outer.width, 1)
                    .inner(Margin::new(geometry.margin, 0));
                if let Some(name) = &style.background {
                    frame.render_widget(Line::from(" ").bg(palette.bg(name)), band);
                }
                content = band.inner(Margin::new(geometry.padding, 0));
                if matches!(row.part, Part::First) && geometry.prefix > 0 {
                    // A trailing space reserves cells without styling the gap.
                    let mut prefix = palette.span(&style.prefix);
                    prefix.content = style.prefix.text.trim_end_matches(' ').into();
                    frame.render_widget(prefix, content);
                }
                content.x += geometry.prefix;
                content.width = geometry.width;
            }
            let summary;
            let mut line = if let Part::Fold = row.part {
                if state.is_some() {
                    hits.targets.push((rect, block(row.anchor, true)));
                }
                let icon = if expanded.contains(&source) {
                    "▾ "
                } else {
                    "▸ "
                };
                let mut line = palette.line(projection.summary(row.anchor));
                line.spans.insert(0, icon.fg(palette.fg("muted")));
                line
            } else if let Some(item) = item.filter(|i| i.info.is_tool() && row.anchor.offset == 0) {
                if state.is_some() && item.is_foldable() {
                    hits.targets.push((rect, block(row.anchor, true)));
                }
                summary = ui.transcript_summary(item, open.contains(&row.anchor), area.width);
                match &summary {
                    Some(spans) => palette.line(spans),
                    None => Line::from(label.fg(palette.fg("warning"))),
                }
            } else {
                let line = Line::from_iter(row.line.spans().map(|s| palette.text(s)));
                match row.line.background {
                    Some(name) => line.bg(palette.bg(name)),
                    None => line,
                }
            };
            if state.is_some_and(|v| v.selected(row.anchor.turn))
                || (state.is_some() && app.panel() == window && top + index == highlight)
            {
                line = line.bg(palette.bg("selected"));
            }
            frame.render_widget(line, content);
        }
        if state.is_some() {
            use std::ops::Bound::{Excluded, Unbounded};
            if tools.contains(&selected) {
                hits.transcript
                    .push((window, Binding::ToggleFold, block(selected, true)));
            }
            let previous = tools.range(..selected).next_back();
            let next = tools.range((Excluded(selected), Unbounded)).next();
            for (binding, at) in [(Binding::PreviousTool, previous), (Binding::NextTool, next)] {
                if let Some(&at) = at {
                    hits.transcript.push((window, binding, block(at, false)));
                }
            }
        }
        Some(scroll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naive_client::{Action, AgentEvent, Change, Effect, Msg};
    use ratatui::{Terminal, backend::TestBackend};

    fn bundled() -> naive_runtime::Runtime {
        let source = naive_runtime::config::Source::Bundled;
        source.load().unwrap().runtime
    }

    #[test]
    fn scrolling_stays_anchored_during_streaming_resizing_and_switching() {
        let mut app = App::default();
        let mut layouts = Transcripts::default();
        app.open("/a".into());
        let session = app.current().unwrap().id;
        app.dispatch(Command::SetDraft {
            session,
            text: "test".into(),
        });
        let Effect::Agent(Action::Submit(prompt)) = app.dispatch(Command::Submit) else {
            panic!()
        };
        let delta = |text: String| {
            Msg::Agent(AgentEvent::Turn {
                run: prompt.run,
                change: Change::Delta {
                    item: "i".into(),
                    text,
                },
            })
        };
        app.update(delta(
            "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight".into(),
        ));
        let ui = bundled();
        let mut render = |app: &App, width: u16| {
            let mut terminal = Terminal::new(TestBackend::new(width + 4, 4)).unwrap();
            let mut scroll = None;
            terminal
                .draw(|frame| {
                    scroll = layouts.draw(
                        frame,
                        frame.area(),
                        app,
                        app.panels.transcript(),
                        &mut Hits::default(),
                        &ui,
                    );
                    layouts.finish_frame();
                })
                .unwrap();
            let first = terminal.backend().buffer()[(2, 0)].symbol().to_owned();
            (scroll.unwrap(), first)
        };
        let (scroll, _) = render(&app, 20);
        app.dispatch(scroll.wheel_up[0].clone());
        let (_, first) = render(&app, 20);
        assert_eq!(first, "t"); // two
        app.open("/b".into());
        assert!(!app.update(delta("\nnine\nten".into())).redraw);
        app.dispatch(Command::Alternate);
        let (scroll, restored) = render(&app, 12);
        assert_eq!(first, restored);
        app.dispatch(scroll.end);
        assert!(app.anchor(session).is_none());
        assert_eq!(render(&app, 12).1, "s"); // seven
    }

    #[test]
    fn changing_an_earlier_command_keeps_the_reply_and_limits_the_preview() {
        use naive_client::{ItemInfo, ItemSnapshot};
        let mut app = App::default();
        app.open("/app".into());
        let session = app.current().unwrap().id;
        app.dispatch(Command::SetDraft {
            session,
            text: "test".into(),
        });
        let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
            panic!()
        };
        let event = |change| {
            Msg::Agent(AgentEvent::Turn {
                run: submission.run,
                change,
            })
        };
        let tool = |status, text| {
            event(Change::Item(ItemSnapshot {
                id: "call".into(),
                info: ItemInfo {
                    kind: "command".into(),
                    title: "Shell   test\x1b".into(),
                    status,
                    data: Default::default(),
                },
                text,
            }))
        };
        app.update(tool(ItemStatus::Running, None));
        app.update(event(Change::Final {
            item: "reply".into(),
            text: "response".into(),
        }));
        let ui = bundled();
        let mut layout = Layout::default();
        layout.refresh(app.current().unwrap(), 40, &ui);
        assert_eq!(layout.visible_rows().len(), 7);
        let reply = layout.visible_rows().last().unwrap().line.text.as_ptr();
        app.update(event(Change::Delta {
            item: "call".into(),
            text: "🍊".repeat(10000) + "\nfirst\nsecond\x1b\n",
        }));
        layout.refresh(app.current().unwrap(), 40, &ui);
        assert_eq!(layout.visible_rows().len(), 9);
        assert_eq!(layout.rows[5].line.text, "first");
        assert!(matches!(layout.rows[5].part, Part::Output { last: false }));
        assert!(matches!(layout.rows[6].part, Part::Output { last: true }));
        assert_eq!(layout.rows[6].line.text, "second");
        assert!(layout.rows.iter().all(|r| !r.line.text.contains('\x1b')));
        assert!(
            layout
                .rows
                .windows(2)
                .all(|pair| pair[0].anchor < pair[1].anchor)
        );
        app.update(tool(ItemStatus::Failed, Some("error".into())));
        layout.refresh(app.current().unwrap(), 40, &ui);
        assert_eq!(layout.visible_rows().len(), 8);
        assert!(layout.rows[4].line.text.contains("failed"));
        assert_eq!(layout.rows[5].line.text, "error");
        assert_eq!(layout.rows[7].line.text, "response");
        assert_eq!(layout.rows[7].line.text.as_ptr(), reply);
    }

    #[test]
    fn thinking_previews_the_latest_rows_and_expands_as_markdown() {
        use naive_client::{ItemInfo, ItemSnapshot};
        let mut app = App::default();
        app.open("/app".into());
        let session = app.current().unwrap().id;
        app.dispatch(Command::SetDraft {
            session,
            text: "test".into(),
        });
        let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
            panic!()
        };
        let thought = |status, title: &str, text: &str| {
            Msg::Agent(AgentEvent::Turn {
                run: submission.run,
                change: Change::Item(ItemSnapshot {
                    id: "r".into(),
                    info: ItemInfo {
                        kind: "thinking".into(),
                        title: title.into(),
                        status,
                        data: Default::default(),
                    },
                    text: Some(text.into()),
                }),
            })
        };
        let ui = bundled();
        let mut layout = Layout::default();
        app.update(thought(ItemStatus::Running, "Thinking…", ""));
        let current = app.current().unwrap();
        layout.refresh(current, 14, &ui);
        assert_eq!(layout.rows.len(), 5);
        assert!(layout.tools.is_empty());
        let item = &current.turns[0].items[0];
        assert_eq!(
            ui.transcript_summary(item, false, 30).unwrap()[0].text,
            "· Thinking…"
        );
        app.update(thought(
            ItemStatus::Running,
            "Thinking…",
            "first\nabcdefghijk",
        ));
        layout.refresh(app.current().unwrap(), 14, &ui);
        assert_eq!(layout.rows.len(), 7);
        assert_eq!(layout.rows[5].line.text, "  abcdefgh");
        assert_eq!(layout.rows[6].line.text, "  ijk");
        assert_eq!(layout.rows[6].line.spans().next().unwrap().1.tone, "muted");
        app.update(thought(
            ItemStatus::Completed,
            "Thought for 12s",
            "**Done**",
        ));
        let session = app.current().unwrap();
        layout.refresh(session, 14, &ui);
        assert_eq!(layout.rows.len(), 5);
        let item = &session.turns[0].items[0];
        assert_eq!(
            ui.transcript_summary(item, false, 30).unwrap()[0].text,
            "▸ Thought for 12s"
        );
        let expanded = layout.tools.clone();
        let (rows, _) = layout.project(session, 10, &expanded, &ui, &Projection::default());
        assert_eq!(rows.get(5).line.text, "Done");
    }

    #[test]
    fn replies_and_pending_edits_are_formatted_with_ordered_positions() {
        use naive_client::{ItemInfo, ItemSnapshot};
        let mut app = App::default();
        app.open("/app".into());
        let session = app.current().unwrap().id;
        let text = "keep *this* as typed".into();
        app.dispatch(Command::SetDraft { session, text });
        let Effect::Agent(Action::Submit(submission)) = app.dispatch(Command::Submit) else {
            panic!()
        };
        let event = |change| {
            Msg::Agent(AgentEvent::Turn {
                run: submission.run,
                change,
            })
        };
        let added: String = (0..40).map(|n| format!("+line {n}\n")).collect();
        let edit = |status| {
            event(Change::Item(ItemSnapshot {
                id: "edit".into(),
                info: ItemInfo {
                    kind: "edit".into(),
                    title: "Create  a.rs".into(),
                    status,
                    data: Default::default(),
                },
                text: Some(format!("/app/a.rs\n@@ -0,0 +1,40 @@\n{added}")),
            }))
        };
        app.update(event(Change::Started(naive_client::ConversationRef {
            provider: "codex".into(),
            native_id: "local".into(),
        })));
        app.update(edit(ItemStatus::Running));
        app.update(event(Change::Delta {
            item: "reply".into(),
            text: "## Done\n- **one**\n".into(),
        }));
        let ui = bundled();
        let mut layout = Layout::default();
        let mut texts = |app: &App| -> Vec<String> {
            layout.refresh(app.current().unwrap(), 40, &ui);
            let rows = layout.visible_rows();
            assert!(rows.windows(2).all(|w| w[0].anchor < w[1].anchor));
            rows.iter().map(|r| r.line.text.clone()).collect()
        };
        let rows = texts(&app);
        assert_eq!(rows[..4], ["", "keep *this* as typed", "", ""]);
        assert_eq!(rows[5], "/app/a.rs");
        assert_eq!(rows[7], " 1 +line 0");
        assert_eq!(rows[5 + DIFF_PREVIEW], "… 26 more lines");
        assert_eq!(rows[rows.len() - 2..], ["Done", "• one"]);
        // An accepted change folds into its header.
        app.update(edit(ItemStatus::Completed));
        assert_eq!(texts(&app).len(), 8);
        app.update(event(Change::Finished(naive_client::Outcome::Completed)));
        let text = "next".into();
        app.dispatch(Command::SetDraft { session, text });
        app.dispatch(Command::Submit);
        assert_eq!(texts(&app)[7..], ["• one", "", "", "next", "Sending…"]);
    }
}
