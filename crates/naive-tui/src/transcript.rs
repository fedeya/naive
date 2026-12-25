//! Terminal rows are disposable. The client remembers a position inside an
//! item, so wrapping at a different width never changes what the user selected.
mod projection;
use projection::Projection;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use naive_client::{
    Anchor, App, Binding, Command, History, Item, ItemStatus, Session, SessionId, WindowId,
};
use naive_ui::{MessageStyle, TextFormat, TextRow, ToolBody, ToolMode, Workspace};
use ratatui::{
    Frame,
    layout::{Margin, Rect},
    style::Stylize,
    text::Line,
};
use unicode_width::UnicodeWidthStr;

use crate::{
    input::{Hits, Scroll, WHEEL, wheel_steps},
    palette::Palette,
};

#[derive(Default)]
pub struct Transcripts {
    layouts: HashMap<(SessionId, u16), Transcript>,
    custom: HashMap<LayoutKey, (Layout, Projection)>,
}

#[derive(Hash, PartialEq, Eq)]
struct LayoutKey {
    session: SessionId,
    width: u16,
    window: WindowId,
    version: u64,
}

#[derive(Default)]
struct Transcript {
    history: u64,
    turns: BTreeMap<usize, Layout>,
    // Tool jumps can cross turns outside the formatted range.
    tools: BTreeSet<Anchor>,
    indexed: usize,
}

// A queued turn has no active provider run yet, but its rows can still change.
fn finished(turn: &naive_client::Turn) -> bool {
    matches!(turn.status, naive_client::Status::Finished(_))
}

#[derive(Default)]
struct Layout {
    // Custom projections track visual slots across all loaded turns.
    tools: BTreeSet<Anchor>,
    history: u64,
    used: bool,
    rows: Vec<Row>,
    finished: bool,
    prompt: Option<(ItemStatus, usize)>,
    // Cache key and row count per active item.
    active: Vec<((u64, ToolMode), usize)>,
    bodies: HashMap<Anchor, Body>,
}

struct Row {
    anchor: Anchor,
    line: TextRow,
    part: Part,
}

enum Part {
    /// The header of a prompt that Lua shows as a foldable item.
    Card(Box<Item>),
    Fold,
    Tool,
    Output {
        last: bool,
    },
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

fn output(
    at: Anchor,
    format: ToolBody,
    text: &str,
    width: usize,
    preview: bool,
    guide: bool,
) -> Vec<Row> {
    let framed = width >= 10 && (guide || !matches!(format, ToolBody::Text(_)));
    let width = if framed { width - 3 } else { width };
    let image = matches!(format, ToolBody::Image(_));
    let lines = format.rows(if image && preview { "" } else { text }, width);
    let skip = if preview && !image {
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

// Use source order even when a projection hides or reorders items.
fn folded_mode(turn: &naive_client::Turn, source: usize) -> ToolMode {
    if turn.active()
        && source == turn.items.len()
        && turn.items.last().is_some_and(|item| item.info.is_tool())
    {
        ToolMode::LivePreview
    } else {
        ToolMode::Folded
    }
}

impl Layout {
    fn refresh(&mut self, session: &Session, turn_index: usize, width: u16, ui: &impl Workspace) {
        self.used = true;
        if self.finished {
            return;
        }
        let turn = &session.turns[turn_index];
        if let Some((status, _)) = self.prompt
            && status != turn.prompt_status
        {
            self.rows.clear();
            self.active.clear();
            self.prompt = None;
        }
        let (_, count) = self.prompt.get_or_insert_with(|| {
            let anchor = Anchor {
                turn: turn_index,
                item: 0,
                offset: 0,
            };
            // Match adjacent message spacing without formatting the previous turn.
            let gap = if turn_index == 0 {
                usize::MAX
            } else {
                match session.turns[turn_index - 1].items.last() {
                    Some(item) if item.info.is_tool() => 0,
                    Some(item) if item.info.kind == "message" => ui.theme().message.after.into(),
                    _ => ui.theme().prompt.after.into(),
                }
            };
            if prompt(
                &mut self.rows,
                anchor,
                Message::Prompt(&turn.prompt, turn.prompt_status),
                gap,
                width,
                ui,
            ) {
                self.tools.insert(anchor);
            }
            (turn.prompt_status, self.rows.len())
        });
        let mut start = *count;
        for (index, item) in turn.items.iter().enumerate() {
            let anchor = Anchor {
                turn: turn_index,
                item: index + 1,
                offset: 0,
            };
            let mode = folded_mode(turn, anchor.item);
            let key = (item.revision, mode);
            if index == self.active.len() {
                let gap = trailing_gap(&self.rows);
                if append_item(&mut self.rows, anchor, item, mode, gap, width, ui) {
                    self.tools.insert(anchor);
                }
                self.active.push((key, self.rows.len() - start));
            } else if self.active[index].0 != key {
                let mut replacement = Vec::new();
                let gap = trailing_gap(&self.rows[..start]);
                if append_item(&mut replacement, anchor, item, mode, gap, width, ui) {
                    self.tools.insert(anchor);
                }
                let end = start + self.active[index].1;
                self.active[index] = (key, replacement.len());
                self.rows.splice(start..end, replacement);
            }
            start += self.active[index].1;
        }
        if finished(turn) {
            self.finished = true;
            self.prompt = None;
            self.active.clear();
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

enum Message<'a> {
    Prompt(&'a str, ItemStatus),
    Item(&'a Item),
}

fn message(
    rows: &mut Vec<Row>,
    anchor: Anchor,
    source: Message,
    gap: usize,
    width: u16,
    ui: &impl Workspace,
) {
    let theme = ui.theme();
    let (text, prompt) = match source {
        Message::Prompt(text, status) => (text, Some(status)),
        Message::Item(item) => (
            item.text.as_str(),
            (item.info.kind == "prompt").then_some(item.info.status),
        ),
    };
    let (kind, style) = if prompt.is_some() {
        ("prompt", &theme.prompt)
    } else {
        ("message", &theme.message)
    };
    let geometry = Geometry::new(style, width);
    let inner = geometry.width.into();
    let actions = ui.transcript_actions(kind, text);
    let lines = if let Message::Item(item) = source
        && prompt.is_none()
        && !item.info.data.is_null()
    {
        ui.transcript_body(item, ToolMode::Folded, inner)
            .message_rows(text, inner, &actions)
    } else {
        ui.transcript_format(kind)
            .message_rows_with_actions(text, inner, &actions)
    };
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

/// Lua can show a prompt as one foldable row, such as a report from another
/// agent. A prompt that was not delivered stays in full. Returns whether it folds.
fn prompt(
    rows: &mut Vec<Row>,
    anchor: Anchor,
    source: Message,
    gap: usize,
    width: u16,
    ui: &impl Workspace,
) -> bool {
    let (text, status) = match source {
        Message::Prompt(text, status) => (text, status),
        Message::Item(item) => (item.text.as_str(), item.info.status),
    };
    let card = matches!(status, ItemStatus::Running | ItemStatus::Completed)
        .then(|| ui.transcript_prompt(text))
        .flatten();
    let Some(item) = card else {
        message(rows, anchor, source, gap, width, ui);
        return false;
    };
    // Keep the spacing of a prompt, which the next block relies on.
    let theme = ui.theme();
    let before = usize::from(theme.prompt.before).saturating_sub(gap);
    let blank = |offset| Row {
        part: Part::Gap,
        ..Row::plain(Anchor { offset, ..anchor }, String::new())
    };
    rows.extend((0..before).map(blank));
    let title = single_line(&item.info.title, width.into());
    // An opened body goes between the header and the gap after it.
    let end = before + item.text.len() + 2;
    rows.push(Row {
        part: Part::Card(Box::new(item)),
        ..Row::plain(
            Anchor {
                offset: before,
                ..anchor
            },
            title,
        )
    });
    rows.extend((end..end + usize::from(theme.prompt.after)).map(blank));
    true
}

/// Enough of a pending change to judge it without expanding the item.
const DIFF_PREVIEW: usize = 16;

// Cache a plain fallback and a bounded preview. Lua only styles visible headers.
fn append_item(
    rows: &mut Vec<Row>,
    anchor: Anchor,
    item: &Item,
    mode: ToolMode,
    gap: usize,
    width: u16,
    ui: &impl Workspace,
) -> bool {
    if item.info.kind == "prompt" {
        return prompt(rows, anchor, Message::Item(item), gap, width, ui);
    }
    if !item.info.is_tool() {
        message(rows, anchor, Message::Item(item), gap, width, ui);
        return false;
    }
    append_tool(rows, anchor, item, mode, width, ui);
    item.is_foldable()
}

fn append_tool(
    rows: &mut Vec<Row>,
    anchor: Anchor,
    item: &Item,
    mode: ToolMode,
    width: u16,
    ui: &impl Workspace,
) {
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
    if item.info.status == ItemStatus::Completed {
        let formatter = ui.transcript_body(item, mode, width);
        if matches!(formatter, ToolBody::Image(_)) {
            rows.extend(output(anchor, formatter, &item.text, width, true, false));
        }
    } else if format == TextFormat::Diff && item.info.status == ItemStatus::Running {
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
        let formatter = ui.transcript_body(item, mode, width);
        if !matches!(formatter, ToolBody::Text(TextFormat::Plain)) {
            for mut row in output(anchor, formatter, tail, width, true, false) {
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

    fn project<'a>(
        &'a mut self,
        rows: &mut Rows<'a>,
        session: &Session,
        width: usize,
        expanded: &BTreeSet<Anchor>,
        ui: &impl Workspace,
        projection: &Projection,
    ) -> &'a BTreeSet<Anchor> {
        let turn = self.rows[0].anchor.turn;
        let last = self.rows.last().unwrap().anchor.turn;
        let expanded = expanded.range(
            Anchor {
                turn,
                item: 0,
                offset: 0,
            }..Anchor {
                turn: last + 1,
                item: 0,
                offset: 0,
            },
        );
        // Where each open body goes, after its header.
        let mut opened = Vec::new();
        for &header in expanded {
            let mut after = self.rows.partition_point(|r| r.anchor <= header);
            while after < self.rows.len() && matches!(self.rows[after - 1].part, Part::Gap) {
                after += 1;
            }
            let row = &self.rows[after - 1];
            let source = projection.source(header).item.checked_sub(1);
            let item = match &row.part {
                Part::Card(item) => item,
                _ => match source.and_then(|i| session.turns[header.turn].items.get(i)) {
                    Some(item) if item.is_foldable() => item,
                    // Delivery failed after the prompt was opened.
                    _ => continue,
                },
            };
            opened.push((header, after));
            let cached = self.bodies.entry(header).or_default();
            cached.used = true;
            if cached.revision != item.revision {
                let value = item.text.strip_suffix('\n').unwrap_or(&item.text);
                let text = if value.is_empty() { "No output" } else { value };
                let format = ui.transcript_body(item, ToolMode::Expanded, width);
                // The reply below a prompt can use the same format, so mark
                // where the body of the prompt ends.
                let guide = matches!(row.part, Part::Card(_));
                cached.rows = output(header, format, text, width, false, guide);
                for body in &mut cached.rows {
                    body.anchor.offset += row.anchor.offset;
                }
                cached.revision = item.revision;
            }
        }
        let mut from = 0;
        for (header, after) in opened {
            rows.push(&self.rows[from..after]);
            rows.push(&self.bodies[&header].rows);
            from = after
                + self.rows[after..].partition_point(|r| {
                    r.anchor.turn == header.turn
                        && r.anchor.item == header.item
                        && !matches!(r.part, Part::Gap)
                });
        }
        let visible = if last + 1 == session.turns.len() || !projection.is_identity() {
            self.visible_rows()
        } else {
            &self.rows
        };
        rows.push(&visible[from..]);
        &self.tools
    }
}

fn gutter(theme: &naive_ui::Theme, width: u16) -> u16 {
    theme.gutter.min(width.saturating_sub(1) / 2)
}

impl Transcript {
    fn viewport(
        &mut self,
        projection: &Projection,
        session: &Session,
        area: Rect,
        position: Option<Anchor>,
        expanded: &BTreeSet<Anchor>,
        ui: &impl Workspace,
    ) -> Option<(Rows<'_>, &BTreeSet<Anchor>)> {
        if self.history != session.history_revision {
            *self = Self {
                history: session.history_revision,
                ..Self::default()
            };
        }
        for (turn, value) in session.turns.iter().enumerate().skip(self.indexed) {
            for (index, item) in value.items.iter().enumerate() {
                if item.is_foldable() {
                    self.tools.insert(Anchor {
                        turn,
                        item: index + 1,
                        offset: 0,
                    });
                }
            }
            if finished(value) {
                self.indexed += 1;
            }
        }

        let width = area.width;
        let inner = usize::from(width - 2 * gutter(&ui.theme(), width));
        let page = usize::from(area.height);
        let last_turn = session.turns.len().checked_sub(1)?;
        let pivot = position.map_or(last_turn, |a| a.turn.min(last_turn));
        // Keep one page of scroll targets on either side of the viewport.
        // Measure whole turns so Markdown and expanded bodies wrap as usual.
        let mut measure = |index| {
            let layout = self.turns.entry(index).or_default();
            if !layout.used {
                layout.refresh(session, index, width, ui);
                // Only a formatted turn knows which prompts fold.
                self.tools.extend(&layout.tools);
            }
            if expanded.is_empty() && (index != pivot || position.is_none()) {
                let count = if index == last_turn {
                    layout.visible_rows().len()
                } else {
                    layout.rows.len()
                };
                return (count, count);
            }
            let mut rows = Rows::default();
            layout.project(&mut rows, session, inner, expanded, ui, projection);
            let at = position
                .filter(|_| index == pivot)
                .map_or(rows.len, |p| rows.position(p));
            (rows.len, at)
        };
        let mut start = pivot;
        let mut end = pivot;
        let (height, mut above) = measure(pivot);
        let mut below = height - above;
        let margin = page.max(WHEEL);
        // A target exactly at the local bottom must not switch to following
        // output when there are more turns beyond the measured range.
        while end < last_turn && below <= page + margin {
            end += 1;
            below += measure(end).0;
        }
        while start > 0 && above < margin + page.saturating_sub(below) {
            start -= 1;
            above += measure(start).0;
        }
        let mut rows = Rows::default();
        for (_, layout) in self.turns.range_mut(start..=end) {
            layout.project(&mut rows, session, inner, expanded, ui, projection);
        }
        Some((rows, &self.tools))
    }
}

impl Transcripts {
    pub fn finish_frame(&mut self) {
        let keep = |layout: &mut Layout| {
            layout
                .bodies
                .retain(|_, body| std::mem::take(&mut body.used));
            std::mem::take(&mut layout.used)
        };
        self.custom.retain(|_, (layout, _)| keep(layout));
        self.layouts.retain(|_, transcript| {
            transcript.turns.retain(|_, layout| keep(layout));
            !transcript.turns.is_empty()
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
        let session = app.window_session(window)?;
        let state = app.panels.window(window);
        let empty = BTreeSet::new();
        let expanded = state.map_or(&empty, |v| &v.expanded);
        let position = app.view_anchor(window, session.id);
        let page = usize::from(area.height);
        let identity = Projection::default();
        let open: BTreeSet<_>;
        let (rows, tools, projection) = if let Some(version) = ui.transcript_view(window) {
            let key = LayoutKey {
                session: session.id,
                width: outer.width,
                window,
                version,
            };
            let (layout, projection) = self.custom.entry(key).or_default();
            if layout.history != session.history_revision {
                *layout = Layout {
                    history: session.history_revision,
                    ..Layout::default()
                };
                *projection = Projection::default();
            }
            projection.refresh(layout, session, window, outer.width, expanded, ui);
            if layout.visible_rows().is_empty() {
                return None;
            }
            open = expanded
                .iter()
                .filter(|a| !a.is_display())
                .filter_map(|a| projection.slot(*a))
                .filter(|a| layout.tools.contains(a))
                .collect();
            let mut rows = Rows::default();
            let tools =
                layout.project(&mut rows, session, area.width.into(), &open, ui, projection);
            (rows, tools, &*projection)
        } else {
            let layouts = self.layouts.entry((session.id, outer.width)).or_default();
            open = expanded
                .iter()
                .copied()
                .filter(|a| !a.is_display())
                .collect();
            let (rows, tools) = layouts.viewport(&identity, session, outer, position, &open, ui)?;
            (rows, tools, &identity)
        };
        // Estimate missing turns from wrapped rows. Splits share one request
        // sized for the largest gap, then remeasure after the page arrives.
        if app.current().is_some_and(|s| s.id == session.id)
            && rows.len < page
            && session.has_older()
            && !session.loading_older
            && !session.older_failed
        {
            let limit = ((page - rows.len) * session.turns.len()).div_ceil(rows.len);
            if !matches!(hits.fill_history, Some(Command::FillHistory { limit: n, .. }) if n >= limit)
            {
                hits.fill_history = Some(Command::FillHistory {
                    session: session.id,
                    revision: session.history_revision,
                    limit,
                });
            }
        }
        let bottom = rows.len.saturating_sub(page);
        let top = position.map_or(bottom, |p| {
            rows.position(projection.position(p)).min(bottom)
        });
        let has_older = session.has_older();
        // A position waits for the history it refers to. The first load restores
        // it and an older page arrives above it.
        if position.is_some()
            && !session.loading_older
            && matches!(session.history, History::Ready | History::Failed(_))
        {
            hits.settled.push((window, session.id, top >= bottom));
        }
        let first = rows.get(top).anchor;
        let last = rows
            .get((top + usize::from(area.height)).min(rows.len) - 1)
            .anchor;
        let header = |at: Anchor| Anchor { offset: 0, ..at };
        let measured = rows.get(0).anchor.turn..=rows.get(rows.len - 1).anchor.turn;
        let in_range = |at: Anchor| measured.contains(&at.turn);
        let block = |target: Anchor, toggle: bool| {
            if !in_range(target) {
                return Command::Block {
                    window,
                    session: session.id,
                    target,
                    toggle,
                    top: Some(target),
                };
            }
            let start = rows.position(target);
            let focus = rows.first_content(start);
            // A block can begin on screen while its first text is below it.
            let row = if start < top || focus >= top + page {
                start.max((focus + 1).saturating_sub(page))
            } else {
                top
            };
            // Moving between blocks at the end keeps following. A toggle holds
            // its place, since an opened body can push the end out of view.
            let hold = toggle || row < bottom || (bottom == 0 && has_older);
            Command::Block {
                window,
                session: session.id,
                target: projection.source(target),
                toggle,
                top: hold.then(|| projection.source(rows.get(row).anchor)),
            }
        };
        let read = |start: usize| Command::Read {
            window,
            session: session.id,
            anchor: (start < bottom).then(|| projection.source(rows.get(start).anchor)),
        };
        // Even a whole page of short turns can fit on screen. Scrolling up
        // must still anchor the first row so the client requests older turns.
        let read_up = |distance| {
            if bottom == 0 && has_older {
                Command::Read {
                    window,
                    session: session.id,
                    anchor: Some(projection.source(first)),
                }
            } else {
                read(top.saturating_sub(distance))
            }
        };
        let scroll = Scroll {
            area: outer,
            up: read_up(1),
            down: read(top + 1),
            wheel_up: wheel_steps(area.height)
                .map(|n| read_up(n * WHEEL))
                .collect(),
            wheel_down: wheel_steps(area.height)
                .map(|n| read(top + n * WHEEL))
                .collect(),
            end: read(bottom),
        };
        let step = ((page + 2) / 4).max(1);
        if top > 0 || has_older {
            hits.bindings
                .push((window, Binding::ScrollUp, read_up(step)));
        }
        if top < bottom {
            hits.bindings
                .push((window, Binding::ScrollDown, read(top + step)));
        }
        hits.bindings.push((window, Binding::PageUp, read_up(page)));
        hits.bindings
            .push((window, Binding::PageDown, read(top + page)));

        let selected = state
            .and_then(|v| v.block)
            .and_then(|a| projection.slot(a))
            .filter(|a| *a >= header(first) && *a <= last)
            .unwrap_or_else(|| header(if position.is_none() { last } else { first }));
        let start = rows.position(selected);
        let end = rows.position(Anchor {
            offset: usize::MAX,
            ..selected
        });
        let highlight = rows.first_content(start);
        let first_block = if projection.is_identity() {
            Anchor {
                turn: 0,
                item: 0,
                offset: 0,
            }
        } else {
            header(rows.get(0).anchor)
        };
        let previous = if highlight < top {
            Some(selected)
        } else if start > 0 {
            Some(header(rows.get(start - 1).anchor))
        } else {
            has_older.then_some(first_block)
        };
        let next = if end + 1 < rows.len {
            Some(header(rows.get(end + 1).anchor))
        } else if projection.is_identity() && selected.turn + 1 < session.turns.len() {
            // A long block may end beyond the viewport's last measured turn.
            Some(Anchor {
                turn: selected.turn + 1,
                item: 0,
                offset: 0,
            })
        } else {
            None
        };
        for (binding, target) in [
            (Binding::FirstBlock, Some(first_block)),
            (Binding::Up, previous),
            (Binding::Down, next),
        ] {
            let Some(target) = target else { continue };
            let command = if state.is_some() {
                block(target, false)
            } else if !in_range(target) || (target == first_block && has_older) {
                Command::Read {
                    window,
                    session: session.id,
                    anchor: Some(projection.source(target)),
                }
            } else {
                read(rows.position(target))
            };
            hits.bindings.push((window, binding, command));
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
            } else if !matches!(
                row.part,
                Part::Tool | Part::Gap | Part::Fold | Part::Card(_)
            ) {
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
            let mut line = if let Some(pixels) = &row.line.pixels {
                crate::graphics::record(&mut hits.graphics, content, pixels);
                crate::graphics::line(pixels, &palette)
            } else if let Part::Fold = row.part {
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
            } else if let Some(item) = match &row.part {
                Part::Card(item) => Some(&**item),
                _ => item.filter(|i| i.info.is_tool() && row.anchor.offset == 0),
            } {
                let target = header(row.anchor);
                if state.is_some() && item.is_foldable() {
                    hits.targets.push((rect, block(target, true)));
                }
                let mode = if open.contains(&target) {
                    ToolMode::Expanded
                } else {
                    folded_mode(&session.turns[source.turn], source.item)
                };
                summary = ui.transcript_summary(item, mode, area.width);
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
            if row.line.pixels.is_none()
                && (state.is_some_and(|v| v.selected(row.anchor.turn))
                    || (state.is_some() && app.panel() == window && top + index == highlight))
            {
                line = line.bg(palette.bg("selected"));
            }
            frame.render_widget(line, content);
            if !matches!(row.part, Part::Padding | Part::Gap) {
                // An image has no text, only cells that approximate it.
                let width = if row.line.pixels.is_some() {
                    0
                } else {
                    content.width
                };
                let inset = (row.line.inset as u16).min(width);
                hits.lines.push(crate::selection::TextLine {
                    area: Rect::new(content.x + inset, content.y, width - inset, 1),
                    join: row.line.join.clone(),
                    tabs: (row.line.tabs.iter())
                        .map(|column| content.x + *column as u16)
                        .collect(),
                });
            }
            for action in &row.line.actions {
                let start = action.range.start.min(content.width.into()) as u16;
                let end = action.range.end.min(content.width.into()) as u16;
                if start < end {
                    let rect = Rect::new(content.x + start, content.y, end - start, 1);
                    if action.underline {
                        frame
                            .buffer_mut()
                            .set_style(rect, ratatui::style::Style::default().underlined());
                    }
                    hits.targets.push((
                        rect,
                        Command::TranscriptAction(session.id, action.value.clone()),
                    ));
                }
            }
        }
        if state.is_some() {
            use std::ops::Bound::{Excluded, Unbounded};
            if tools.contains(&selected) {
                hits.bindings
                    .push((window, Binding::ToggleFold, block(selected, true)));
            }
            let previous = tools.range(..selected).next_back();
            let next = tools.range((Excluded(selected), Unbounded)).next();
            for (binding, at) in [(Binding::PreviousTool, previous), (Binding::NextTool, next)] {
                if let Some(&at) = at {
                    hits.bindings.push((window, binding, block(at, false)));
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

    fn history(count: usize, older: Option<String>) -> App {
        use naive_client::{ConversationRef, HistoricalTurn, Outcome};
        let mut app = App::default();
        app.open("/a".into());
        let mut saved = app.saved_state();
        let conversation = ConversationRef {
            provider: "codex".into(),
            native_id: "thread".into(),
        };
        saved.sessions[0].conversation = Some(conversation.clone());
        let (mut app, focus) = App::restore(saved);
        assert!(matches!(
            app.dispatch(focus),
            Effect::Agent(Action::LoadHistory { limit: 1, .. })
        ));
        let session = app.current().unwrap().id;
        app.update(Msg::Agent(AgentEvent::History {
            session,
            conversation,
            older,
            result: Ok((0..count)
                .map(|n| HistoricalTurn {
                    prompt: n.to_string(),
                    items: vec![],
                    outcome: Outcome::Completed,
                })
                .collect()),
        }));
        app
    }

    #[tokio::test]
    async fn fill_uses_the_rendered_height_and_stops_when_full() {
        use naive_client::{HistoricalTurn, Outcome};
        use ratatui::layout::Size;
        use tokio::sync::{mpsc, oneshot};
        use tokio::time::{Duration, timeout};

        let mut app = history(1, Some("older".into()));
        let session = app.current().unwrap().id;
        let conversation = app.current().unwrap().conversation.clone().unwrap();
        let mut ui = bundled();
        let (_tx, rx) = mpsc::channel(1);
        let mut tui = crate::Tui::new(rx);
        tui.screen.attach(
            1,
            crate::View {
                size: Size::new(100, 30),
                cell: None,
                directory: "/".into(),
                notice: None,
                clipboard: mpsc::channel(1).0,
                close: oneshot::channel().0,
            },
        );
        tui.draw(&mut app, &mut ui);
        let command = timeout(Duration::from_secs(1), tui.next_command(&mut app))
            .await
            .unwrap()
            .unwrap();
        let Effect::Agent(Action::LoadHistory { limit, cursor, .. }) = app.dispatch(command) else {
            panic!("expected a page to fill the transcript")
        };
        assert_eq!(cursor.as_deref(), Some("older"));
        assert!((1..10).contains(&limit));
        tui.draw(&mut app, &mut ui);
        assert!(tui.hits.fill_history.is_none());
        app.update(Msg::Agent(AgentEvent::History {
            session,
            conversation: conversation.clone(),
            older: Some("more".into()),
            result: Ok(vec![HistoricalTurn {
                prompt: "wrapped ".repeat(500),
                items: vec![],
                outcome: Outcome::Completed,
            }]),
        }));
        tui.draw(&mut app, &mut ui);
        assert!(tui.hits.fill_history.is_none());
        assert_eq!(app.anchor(session), None);

        // A larger viewport can reveal more space without a scroll event.
        tui.screen
            .accept(1, crossterm::event::Event::Resize(150, 90));
        tui.draw(&mut app, &mut ui);
        let command = timeout(Duration::from_secs(1), tui.next_command(&mut app))
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(app.dispatch(command), Effect::Agent(Action::LoadHistory { cursor: Some(c), .. }) if c == "more")
        );
        app.update(Msg::Agent(AgentEvent::History {
            session,
            conversation,
            older: None,
            result: Err("unavailable".into()),
        }));
        tui.draw(&mut app, &mut ui);
        assert!(
            timeout(Duration::from_millis(20), tui.next_command(&mut app))
                .await
                .is_err()
        );
    }

    #[test]
    fn long_history_formats_only_nearby_turns_and_pages_in_both_directions() {
        let mut app = history(1000, None);
        let session = app.current().unwrap().id;
        let window = app.panels.native_transcript();
        let ui = bundled();
        let mut layouts = Transcripts::default();
        let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
        let mut render = |app: &App, binding| {
            let mut hits = Hits::default();
            terminal
                .draw(|frame| {
                    layouts.draw(frame, frame.area(), app, window, &mut hits, &ui);
                    layouts.finish_frame();
                })
                .unwrap();
            let cached = &layouts.layouts[&(session, 80)].turns;
            assert!(cached.len() < 20);
            let command = hits
                .bindings
                .into_iter()
                .find(|(_, b, _)| *b == binding)
                .unwrap()
                .2;
            (
                command,
                *cached.first_key_value().unwrap().0,
                *cached.last_key_value().unwrap().0,
            )
        };
        let (first, start, end) = render(&app, Binding::FirstBlock);
        assert!(start > 980);
        assert_eq!(end, 999);
        app.dispatch(first);
        assert_eq!(app.anchor(session).unwrap().turn, 0);
        let (down, start, end) = render(&app, Binding::PageDown);
        assert_eq!(start, 0);
        assert!(end < 20);
        app.dispatch(down);
        let page = app.anchor(session).unwrap();
        assert!(page.turn > 0);
        for _ in 0..20 {
            let (down, _, _) = render(&app, Binding::PageDown);
            app.dispatch(down);
        }
        for _ in 0..20 {
            let (up, _, _) = render(&app, Binding::PageUp);
            app.dispatch(up);
        }
        assert_eq!(app.anchor(session), Some(page));
    }

    #[test]
    fn scrolling_up_requests_older_turns_even_when_the_page_fits() {
        let mut app = history(5, Some("before".into()));
        let mut terminal = Terminal::new(TestBackend::new(80, 60)).unwrap();
        let mut scroll = None;
        let mut hits = Hits::default();
        terminal
            .draw(|frame| {
                scroll = Transcripts::default().draw(
                    frame,
                    frame.area(),
                    &app,
                    app.panels.native_transcript(),
                    &mut hits,
                    &bundled(),
                );
            })
            .unwrap();
        let scroll = scroll.unwrap();
        assert!(matches!(scroll.end, Command::Read { anchor: None, .. }));
        for binding in [Binding::ScrollUp, Binding::PageUp] {
            assert!(
                hits.bindings
                    .iter()
                    .any(|(_, b, cmd)| *b == binding && *cmd == scroll.up)
            );
        }
        assert_eq!(scroll.wheel_up[0], scroll.up);
        assert!(
            matches!(app.dispatch(scroll.up), Effect::Agent(Action::LoadHistory {
            cursor: Some(cursor), limit: 10, ..
        }) if cursor == "before")
        );
        assert_eq!(app.dispatch(scroll.wheel_up[0].clone()), Effect::None);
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
        layout.refresh(app.current().unwrap(), 0, 40, &ui);
        assert_eq!(layout.visible_rows().len(), 7);
        let reply = layout.visible_rows().last().unwrap().line.text.as_ptr();
        app.update(event(Change::Delta {
            item: "call".into(),
            text: "🍊".repeat(10000) + "\nfirst\nsecond\x1b\n",
        }));
        layout.refresh(app.current().unwrap(), 0, 40, &ui);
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
        layout.refresh(app.current().unwrap(), 0, 40, &ui);
        assert_eq!(layout.visible_rows().len(), 8);
        assert!(layout.rows[4].line.text.contains("failed"));
        assert_eq!(layout.rows[5].line.text, "error");
        assert_eq!(layout.rows[7].line.text, "response");
        assert_eq!(layout.rows[7].line.text.as_ptr(), reply);
    }

    #[test]
    fn live_preview_moves_between_tools_and_expires_without_a_reply() {
        use naive_client::{ItemInfo, ItemSnapshot, Outcome};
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
        let image = |id: &str| {
            Change::Item(ItemSnapshot {
                id: id.into(),
                info: ItemInfo {
                    kind: "tool".into(),
                    title: id.into(),
                    status: ItemStatus::Completed,
                    data: serde_json::json!({"thumbnail": {"columns": 1, "rows": 1, "rgba": "/wAA/w=="}}),
                },
                text: Some(id.into()),
            })
        };
        let ui = bundled();
        let mut full = Layout::default();
        let mut custom = Layout::default();
        let mut projection = Projection::default();
        for (change, expected) in [
            (image("a"), Some(1)),
            (image("b"), Some(2)),
            (Change::Finished(Outcome::Interrupted), None),
        ] {
            app.update(Msg::Agent(AgentEvent::Turn {
                run: submission.run,
                change,
            }));
            let session = app.current().unwrap();
            full.refresh(session, 0, 80, &ui);
            projection.refresh(
                &mut custom,
                session,
                app.panels.native_transcript(),
                80,
                &BTreeSet::new(),
                &ui,
            );
            for layout in [&full, &custom] {
                let previews: BTreeSet<_> = layout
                    .rows
                    .iter()
                    .filter(|row| row.line.pixels.is_some())
                    .map(|row| row.anchor.item)
                    .collect();
                assert_eq!(previews, expected.into_iter().collect());
            }
        }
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
        layout.refresh(current, 0, 14, &ui);
        assert_eq!(layout.rows.len(), 5);
        assert!(!current.turns[0].items[0].is_foldable());
        let item = &current.turns[0].items[0];
        assert_eq!(
            ui.transcript_summary(item, ToolMode::Folded, 30).unwrap()[0].text,
            "· Thinking…"
        );
        app.update(thought(
            ItemStatus::Running,
            "Thinking…",
            "first\nabcdefghijk",
        ));
        layout.refresh(app.current().unwrap(), 0, 14, &ui);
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
        layout.refresh(session, 0, 14, &ui);
        assert_eq!(layout.rows.len(), 5);
        let item = &session.turns[0].items[0];
        assert_eq!(
            ui.transcript_summary(item, ToolMode::Folded, 30).unwrap()[0].text,
            "▸ Thought for 12s"
        );
        let expanded = BTreeSet::from([Anchor {
            turn: 0,
            item: 1,
            offset: 0,
        }]);
        let mut rows = Rows::default();
        layout.project(
            &mut rows,
            session,
            10,
            &expanded,
            &ui,
            &Projection::default(),
        );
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
            layout.refresh(app.current().unwrap(), 0, 40, &ui);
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
        let mut next = Layout::default();
        next.refresh(app.current().unwrap(), 1, 40, &ui);
        assert_eq!(
            layout
                .rows
                .iter()
                .skip(7)
                .chain(next.visible_rows())
                .map(|r| r.line.text.as_str())
                .collect::<Vec<_>>(),
            ["• one", "", "", "next", ""]
        );
    }
}
