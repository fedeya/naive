//! Terminal rows are disposable. The client remembers a position inside an
//! item, so wrapping at a different width never changes what the user selected.
mod projection;
use projection::{Content, Plan, Projection, View, measure_block};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use naive_client::{
    Anchor, App, Binding, Command, History, Item, ItemStatus, Session, SessionId, Turn, WindowId,
};
use naive_ui::{MessageStyle, TextFormat, TextRow, ToolBody, ToolMode, TranscriptView, Workspace};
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
    layouts: HashMap<LayoutKey, Transcript>,
}

// Each window opens its own folds, which decide what a layout contains.
#[derive(Hash, PartialEq, Eq)]
struct LayoutKey {
    session: SessionId,
    width: u16,
    window: WindowId,
}

type SummaryCache = HashMap<(usize, usize, ToolMode), (u64, u16, Option<Rc<[naive_ui::Span]>>)>;

#[derive(Default)]
struct Transcript {
    align_end: bool,
    version: Option<TranscriptView>,
    history: u64,
    projection: Projection,
    turns: BTreeMap<usize, Layout>,
    summaries: SummaryCache,
}

// A queued turn has no active provider run yet, but its rows can still change.
fn finished(turn: &Turn) -> bool {
    matches!(turn.status, naive_client::Status::Finished(_))
}

/// The formatted rows of one turn.
#[derive(Default)]
struct Layout {
    used: bool,
    /// The plan and leading gap that the rows match.
    measured: Option<(u64, usize)>,
    slots: Vec<Measured>,
    rows: Vec<Row>,
    bodies: HashMap<Anchor, Body>,
}

/// What the rows of a slot depend on, and how many there are.
struct Measured {
    id: usize,
    revision: Option<u64>,
    mode: ToolMode,
    gap: usize,
    rows: usize,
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
    /// The heading of a block.
    fn heading(anchor: Anchor, text: String) -> Self {
        placed(anchor, TextRow::plain(0, text), Part::Tool)
    }
}

/// The position of a formatted row inside its item.
fn place(line: &TextRow) -> u64 {
    match line.filler {
        Some(row) => Anchor::before(line.offset, row),
        None => line.offset as u64,
    }
}

fn placed(at: Anchor, line: TextRow, part: Part) -> Row {
    let offset = place(&line);
    Row {
        anchor: Anchor { offset, ..at },
        line,
        part,
    }
}

/// Place formatted text inside an item.
fn body(at: Anchor, lines: impl IntoIterator<Item = TextRow>) -> impl Iterator<Item = Row> {
    lines
        .into_iter()
        .map(move |line| placed(at, line, Part::Tool))
}

/// Columns of the guide beside the output of a tool.
const GUIDE: usize = 3;
const GUIDE_MIN: usize = 10;

fn frame_rows(rows: &mut [Row]) {
    let count = rows.len();
    for (index, row) in rows.iter_mut().enumerate() {
        row.part = Part::Output {
            last: index + 1 == count,
        };
    }
}

fn output(at: Anchor, format: ToolBody, text: &str, width: usize, preview: bool) -> Vec<Row> {
    let framed = width >= GUIDE_MIN && !matches!(format, ToolBody::Text(_));
    let width = if framed { width - GUIDE } else { width };
    let image = matches!(format, ToolBody::Image(_));
    let lines = format.rows(if image && preview { "" } else { text }, width);
    let skip = if preview && !image {
        lines.len().saturating_sub(2)
    } else {
        0
    };
    let mut rows: Vec<_> = body(at, lines).skip(skip).collect();
    if framed {
        frame_rows(&mut rows);
    }
    rows
}

// Use source order even when a projection hides or reorders items.
fn folded_mode(turn: &Turn, source: usize) -> ToolMode {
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
    /// Format what changed. `lead` is the gap that the previous turn leaves.
    fn refresh(
        &mut self,
        plan: &Plan,
        turn: &Turn,
        index: usize,
        lead: usize,
        width: u16,
        ui: &impl Workspace,
    ) {
        self.used = true;
        if self.measured == Some((plan.serial, lead)) {
            return;
        }
        self.measured = Some((plan.serial, lead));
        let mut start = 0;
        for (item, slot) in plan.visible.iter().enumerate() {
            let anchor = Anchor {
                turn: index,
                item,
                offset: 0,
            };
            let gap = if start == 0 {
                lead
            } else {
                trailing_gap(&self.rows[..start])
            };
            let mode = folded_mode(turn, slot.id);
            let old = self.slots.get(item);
            // A delta to one source must not reformat earlier Markdown or logs.
            if let Some(old) = old
                && slot.revision.is_some()
                && (old.id, old.revision, old.mode, old.gap) == (slot.id, slot.revision, mode, gap)
            {
                start += old.rows;
                continue;
            }
            let end = start + old.map_or(0, |old| old.rows);
            self.bodies.remove(&anchor);
            let rows = measure_block(slot, turn, anchor, mode, gap, width, ui);
            let measured = Measured {
                id: slot.id,
                revision: slot.revision,
                mode,
                gap,
                rows: rows.len(),
            };
            self.rows.splice(start..end, rows);
            start += measured.rows;
            if item == self.slots.len() {
                self.slots.push(measured);
            } else {
                self.slots[item] = measured;
            }
        }
        self.slots.truncate(plan.visible.len());
        self.rows.truncate(start);
        self.bodies.retain(|at, _| at.item < plan.visible.len());
    }
}

fn trailing_gap(rows: &[Row]) -> usize {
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
    // Offset zero always starts the block. Text keeps its byte positions so a
    // resize can find it after wrapping. The rows without text above it share
    // one count, whoever made them. A gap that the previous block replaces
    // still counts, so the rows below keep their positions without it.
    let empty = |byte| TextRow::plain(byte, String::new());
    let before = usize::from(style.before);
    let top = before + usize::from(style.top);
    for n in gap.min(before)..top {
        let mut line = empty(0);
        if !rows.is_empty() {
            line.offset = 1;
            line.filler = Some(n);
        }
        let part = if n < before { Part::Gap } else { Part::Padding };
        rows.push(placed(anchor, line, part));
    }
    // The text can start with an image or a border.
    let lines = lines.into_iter().map(|mut line| {
        if line.offset == 1 {
            line.filler = line.filler.map(|n| top + n);
        }
        line
    });
    for (i, mut row) in body(anchor, lines).enumerate() {
        if rows.is_empty() {
            row.anchor.offset = 0;
        }
        row.part = if i == 0 { Part::First } else { Part::Continued };
        rows.push(row);
    }
    let blank = |rows: &mut Vec<Row>, line: TextRow, part| {
        let line = line.fill(rows.last().map(|above| &above.line));
        rows.push(placed(anchor, line, part));
    };
    let end = text.len() + 1;
    let delivery = match prompt {
        Some(ItemStatus::Failed | ItemStatus::Declined) => Some("Send failed"),
        Some(ItemStatus::Interrupted) => Some("Not confirmed"),
        _ => None,
    };
    let mut bottom = usize::from(style.bottom);
    if let Some(label) = delivery {
        blank(rows, TextRow::muted(end, label.into()), Part::Padding);
        bottom = bottom.saturating_sub(1);
    }
    for _ in 0..bottom {
        blank(rows, empty(end), Part::Padding);
    }
    for _ in 0..style.after {
        blank(rows, empty(end), Part::Gap);
    }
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
) {
    if !item.info.is_tool() {
        message(rows, anchor, Message::Item(item), gap, width, ui);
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
    rows.push(Row::heading(
        anchor,
        format!("{icon} {title}{status}{exit}"),
    ));
    if item.info.status == ItemStatus::Completed {
        let formatter = ui.transcript_body(item, mode, width);
        if matches!(formatter, ToolBody::Image(_)) {
            rows.extend(output(anchor, formatter, &item.text, width, true));
        }
    } else if format == TextFormat::Diff && item.info.status == ItemStatus::Running {
        if item.text.is_empty() {
            return;
        }
        let mut diff: Vec<_> = body(anchor, format.rows(&item.text, width)).collect();
        let hidden = diff.len().saturating_sub(DIFF_PREVIEW);
        if hidden > 1 {
            // The label stands for the lines it hides.
            let offset = diff[DIFF_PREVIEW].line.offset;
            diff.truncate(DIFF_PREVIEW);
            let label = TextRow::muted(offset, format!("… {hidden} more lines"));
            diff.push(placed(anchor, label, Part::Tool));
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
                let line = TextRow::muted(start + row.offset, format!("  {}", row.text));
                rows.push(placed(anchor, line, Part::Tool));
            }
            return;
        }
        let formatter = ui.transcript_body(item, mode, width);
        if !matches!(formatter, ToolBody::Text(TextFormat::Plain)) {
            for mut row in output(anchor, formatter, tail, width, true) {
                row.line.offset += start;
                row.anchor.offset = place(&row.line);
                rows.push(row);
            }
            return;
        }
        let from = tail.rmatch_indices('\n').nth(1).map_or(0, |(i, _)| i + 1);
        let mut offset = 1 + start + from;
        for line in tail[from..].split('\n') {
            if !line.is_empty() {
                let line = TextRow::plain(offset, format!("  {}", single_line(line, width)));
                rows.push(placed(anchor, line, Part::Tool));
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

    /// Keep the gap cached for the next block, but don't draw it above the composer.
    fn trim(&mut self) {
        while let Some((start, chunk)) = self.chunks.last_mut() {
            *chunk = &chunk[..chunk.len() - trailing_gap(chunk)];
            self.len = *start + chunk.len();
            if !chunk.is_empty() {
                return;
            }
            self.chunks.pop();
        }
    }

    // Every block has at least one content row after its optional spacing.
    fn first_content(&self, mut index: usize) -> usize {
        while matches!(self.get(index).part, Part::Padding | Part::Gap) {
            index += 1;
        }
        index
    }

    /// The row that shows a position. A row without text only shows its own,
    /// so any text around it is in the row of text above.
    fn position(&self, at: Anchor) -> usize {
        if self.chunks.is_empty() {
            return 0;
        }
        let index = self
            .chunks
            .partition_point(|(_, rows)| rows[0].anchor <= at);
        let (start, chunk) = self.chunks[index.saturating_sub(1)];
        let mut index = start + chunk.partition_point(|r| r.anchor <= at).saturating_sub(1);
        // Every block starts with a row at offset zero, which ends the search.
        while index > 0 && at.is_text() && self.get(index).anchor.is_filler() {
            index -= 1;
        }
        index
    }
}

impl Layout {
    /// Add the rows of this turn, with the bodies of its open tools.
    fn project<'a>(
        &'a mut self,
        rows: &mut Rows<'a>,
        turn: &Turn,
        width: usize,
        open: &BTreeSet<Anchor>,
        ui: &impl Workspace,
        projection: &Projection,
    ) {
        let Some(first) = self.rows.first().map(|row| row.anchor.turn) else {
            return;
        };
        let at = |turn| Anchor {
            turn,
            item: 0,
            offset: 0,
        };
        let open = open.range(at(first)..at(first + 1));
        for &header in open.clone() {
            let item = &turn.items[projection.source(header).item - 1];
            let cached = self.bodies.entry(header).or_default();
            cached.used = true;
            if cached.revision != item.revision {
                let value = item.text.strip_suffix('\n').unwrap_or(&item.text);
                let text = if value.is_empty() { "No output" } else { value };
                let format = ui.transcript_body(item, ToolMode::Expanded, width);
                cached.rows = output(header, format, text, width, false);
                cached.revision = item.revision;
            }
        }
        let mut from = 0;
        for header in open {
            let after = self.rows.partition_point(|r| r.anchor <= *header);
            rows.push(&self.rows[from..after]);
            rows.push(&self.bodies[header].rows);
            from = after + self.rows[after..].partition_point(|r| r.anchor.item == header.item);
        }
        rows.push(&self.rows[from..]);
    }
}

fn gutter(theme: &naive_ui::Theme, width: u16) -> u16 {
    theme.gutter.min(width.saturating_sub(1) / 2)
}

impl Transcript {
    /// Format the turns around the reading position. Measure whole turns so
    /// Markdown and expanded bodies wrap as usual.
    fn viewport(
        &mut self,
        session: &Session,
        view: View,
        page: usize,
        position: Option<Anchor>,
        ui: &impl Workspace,
    ) -> Option<(
        Rows<'_>,
        &mut Projection,
        BTreeSet<Anchor>,
        &mut SummaryCache,
    )> {
        if self.history != session.history_revision || self.version != Some(view.version) {
            *self = Self {
                history: session.history_revision,
                version: Some(view.version),
                ..Self::default()
            };
        }
        let last_turn = session.turns.len().checked_sub(1)?;
        let inner = usize::from(view.width - 2 * gutter(&ui.theme(), view.width));
        let pivot = position.map_or(last_turn, |a| a.turn.min(last_turn));
        let Self {
            projection,
            turns,
            summaries,
            ..
        } = self;
        let mut open = BTreeSet::new();
        // Keep one page of scroll targets on either side of the viewport.
        let mut measure = |index: usize| {
            let turn = &session.turns[index];
            let lead = projection.lead(session, index, view, ui);
            let plan = projection.turn(session, index, view, ui);
            let layout = turns.entry(index).or_default();
            layout.refresh(plan, turn, index, lead, view.width, ui);
            let at = |turn| Anchor {
                turn,
                item: 0,
                offset: 0,
            };
            open.extend(
                view.expanded
                    .range(at(index)..at(index + 1))
                    .filter(|a| !a.is_display())
                    .filter_map(|a| projection.slot(*a))
                    .filter(|a| projection.is_tool(*a)),
            );
            let mut rows = Rows::default();
            layout.project(&mut rows, turn, inner, &open, ui, projection);
            let at = position
                .filter(|_| index == pivot)
                .map_or(rows.len, |p| rows.position(projection.position(p)));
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
        for (&index, layout) in turns.range_mut(start..=end) {
            let turn = &session.turns[index];
            layout.project(&mut rows, turn, inner, &open, ui, projection);
        }
        if end == last_turn {
            rows.trim();
        }
        (rows.len > 0).then_some((rows, projection, open, summaries))
    }
}

impl Transcripts {
    pub fn finish_frame(&mut self, previous: Option<SessionId>) {
        // Keep one viewport warm for Alternate. Drop expanded tool output and
        // let viewport() check the history and Lua versions when it returns.
        let mut spare = previous;
        self.layouts.retain(|key, transcript| {
            if spare == Some(key.session) && !transcript.turns.values().any(|turn| turn.used) {
                spare = None;
                for turn in transcript.turns.values_mut() {
                    turn.bodies.clear();
                }
                return true;
            }
            transcript.turns.retain(|_, layout| {
                layout
                    .bodies
                    .retain(|_, body| std::mem::take(&mut body.used));
                std::mem::take(&mut layout.used)
            });
            transcript.projection.prune(&transcript.turns);
            transcript
                .summaries
                .retain(|&(turn, _, _), _| transcript.turns.contains_key(&turn));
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
        let version = ui.transcript_view(window);
        let view = View {
            window,
            width: outer.width,
            version,
            expanded,
        };
        let key = LayoutKey {
            session: session.id,
            width: outer.width,
            window,
        };
        let transcript = self.layouts.entry(key).or_default();
        // Older pages arrive above the visible turns. Leave room there from
        // the first frame, even if the final page won't fill the window.
        let align_end = transcript.align_end || (position.is_none() && session.has_older());
        let (rows, projection, open, summaries) =
            transcript.viewport(session, view, page, position, ui)?;
        let padding = if align_end {
            page.saturating_sub(rows.len)
        } else {
            0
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
        let selected = state
            .and_then(|v| v.block)
            .and_then(|a| projection.slot(a))
            .filter(|a| *a >= header(first) && *a <= last)
            .unwrap_or_else(|| header(if position.is_none() { last } else { first }));
        let start = rows.position(selected);
        // These can be beyond the formatted turns.
        let turns = session.turns.len();
        let first_block = projection
            .first_block(session, 0..turns, view, ui)
            .unwrap_or(selected);
        let next_turn = projection.first_block(session, selected.turn + 1..turns, view, ui);
        let tools = state.is_some().then(|| {
            let mut tool = |forward| projection.tool(session, selected, forward, view, ui);
            [
                (Binding::PreviousTool, tool(false)),
                (Binding::NextTool, tool(true)),
            ]
        });
        let projection = &*projection;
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

        let end = rows.position(Anchor {
            offset: Anchor::END,
            ..selected
        });
        let highlight = rows.first_content(start);
        let previous = if highlight < top {
            Some(selected)
        } else if start > 0 {
            Some(header(rows.get(start - 1).anchor))
        } else {
            has_older.then_some(first_block)
        };
        let next = if end + 1 < rows.len {
            Some(header(rows.get(end + 1).anchor))
        } else {
            next_turn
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
        // Rows of a table follow each other, and their numbers only grow.
        let (mut table, mut table_row) = (0, None);
        for (index, rect) in area.rows().skip(padding).enumerate() {
            if top + index >= rows.len {
                break;
            }
            let row = rows.get(top + index);
            let cells = row.line.cells.as_ref().map(|cells| cells.row);
            if cells.is_some_and(|row| table_row.is_none_or(|last| row < last)) {
                table += 1;
            }
            table_row = cells;
            let label = row.line.text.as_str();
            let source = projection.source(row.anchor);
            let item = source
                .item
                .checked_sub(1)
                .and_then(|i| session.turns[source.turn].items.get(i));
            let mut content = rect;
            if let Part::Output { last } = row.part {
                let guide = if last { " ╰ " } else { " │ " };
                let style = match &projection.content(row.anchor).content {
                    Content::Text(text) => text.guide.as_deref(),
                    _ => None,
                };
                frame.render_widget(guide.fg(palette.fg(style.unwrap_or("muted"))), content);
                content.x += GUIDE as u16;
                content.width -= GUIDE as u16;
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
                let mut line = match &projection.content(row.anchor).content {
                    Content::Fold(summary) => palette.line(summary),
                    _ => Line::default(),
                };
                line.spans.insert(0, icon.fg(palette.fg("muted")));
                line
            } else if source.is_display()
                && let Content::Lines(lines) = &projection.content(row.anchor).content
            {
                let styled = &lines[row.line.offset];
                let line = palette.line(&styled.spans);
                match &styled.background {
                    Some(name) => line.bg(palette.bg(name)),
                    None => line,
                }
            } else if let Some(item) = item.filter(|i| i.info.is_tool() && row.anchor.offset == 0) {
                if state.is_some() && item.is_foldable() {
                    hits.targets.push((rect, block(row.anchor, true)));
                }
                let mode = if open.contains(&row.anchor) {
                    ToolMode::Expanded
                } else {
                    folded_mode(&session.turns[source.turn], source.item)
                };
                let entry = summaries.entry((source.turn, source.item, mode));
                let cached = match entry {
                    std::collections::hash_map::Entry::Occupied(occupied)
                        if occupied.get().0 == item.revision && occupied.get().1 == area.width =>
                    {
                        occupied.into_mut()
                    }
                    std::collections::hash_map::Entry::Occupied(occupied) => {
                        let rendered = ui
                            .transcript_summary(item, mode, area.width)
                            .map(Rc::<[naive_ui::Span]>::from);
                        let slot = occupied.into_mut();
                        *slot = (item.revision, area.width, rendered);
                        slot
                    }
                    std::collections::hash_map::Entry::Vacant(vacant) => {
                        let rendered = ui
                            .transcript_summary(item, mode, area.width)
                            .map(Rc::<[naive_ui::Span]>::from);
                        vacant.insert((item.revision, area.width, rendered))
                    }
                };
                match &cached.2 {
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
                let visual = state.is_some_and(|v| v.selection.is_some());
                let name = if visual { "text.selected" } else { "selected" };
                line = line.bg(palette.bg(name));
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
                let text = |start: u16, end: u16, join, cell| crate::selection::TextLine {
                    area: Rect::new(content.x + start, content.y, end - start, 1),
                    join,
                    tabs: (row.line.tabs.iter())
                        .map(|column| content.x + *column as u16)
                        .collect(),
                    cell,
                };
                match &row.line.cells {
                    None => (hits.lines).push(text(inset, width, row.line.join.clone(), None)),
                    Some(cells) => {
                        let clip = |range: &std::ops::Range<usize>| {
                            let end = range.end.min(width.into()) as u16;
                            ((range.start as u16).min(end), end)
                        };
                        let cell = |column, (left, right)| crate::selection::Cell {
                            table,
                            row: cells.row,
                            column,
                            left: content.x + left,
                            right: content.x + right,
                        };
                        // A border is there to be seen, not copied.
                        if cells.columns.is_empty() && cells.text.is_empty() {
                            hits.lines.push(text(0, 0, None, Some(cell(0, (0, 0)))));
                        }
                        // A cell takes the whole row if the table has no box.
                        let bounds = |column| cells.columns.get(column).map_or((0, width), clip);
                        for part in &cells.text {
                            let bounds = bounds(part.column);
                            let (start, end) = match clip(&part.columns) {
                                (start, end) if start == end => (bounds.0, bounds.0),
                                columns => columns,
                            };
                            let cell = cell(part.column, bounds);
                            hits.lines
                                .push(text(start, end, part.join.clone(), Some(cell)));
                        }
                        for column in 0..cells.columns.len() {
                            if cells.text.iter().all(|part| part.column != column) {
                                let bounds = bounds(column);
                                let cell = cell(column, bounds);
                                hits.lines.push(text(bounds.0, bounds.0, None, Some(cell)));
                            }
                        }
                    }
                }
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
        if let Some(tools) = tools {
            if projection.is_tool(selected) {
                hits.bindings
                    .push((window, Binding::ToggleFold, block(selected, true)));
            }
            for (binding, at) in tools {
                if let Some(at) = at {
                    hits.bindings.push((window, binding, block(at, false)));
                }
            }
        }
        transcript.align_end = padding > 0;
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

    /// One turn outside a window, with every tool closed.
    #[derive(Default)]
    struct Single {
        projection: Projection,
        layout: Layout,
        custom: bool,
    }

    impl std::ops::Deref for Single {
        type Target = Layout;
        fn deref(&self) -> &Layout {
            &self.layout
        }
    }

    impl Single {
        fn refresh(&mut self, app: &App, index: usize, width: u16, ui: &naive_runtime::Runtime) {
            let session = app.current().unwrap();
            let window = app.panels.native_transcript();
            let mut version = ui.transcript_view(window);
            assert!(!version.custom);
            version.custom = self.custom;
            let view = View {
                window,
                width,
                version,
                expanded: &BTreeSet::new(),
            };
            let lead = self.projection.lead(session, index, view, ui);
            let plan = self.projection.turn(session, index, view, ui);
            let turn = &session.turns[index];
            self.layout.refresh(plan, turn, index, lead, width, ui);
        }

        fn visible_rows(&self) -> &[Row] {
            &self.rows[..self.rows.len() - trailing_gap(&self.rows)]
        }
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
    fn older_images_fill_the_space_above_the_latest_turn() {
        use naive_client::{HistoricalTurn, ItemInfo, ItemSnapshot, Outcome};

        for height in [14, 50] {
            let mut app = history(1, Some("older".into()));
            let session = app.current().unwrap().id;
            let conversation = app.current().unwrap().conversation.clone().unwrap();
            let mut terminal = Terminal::new(TestBackend::new(80, height)).unwrap();
            let mut layouts = Transcripts::default();
            let ui = bundled();
            let mut draw = |app: &App| {
                let mut hits = Hits::default();
                let frame = terminal
                    .draw(|frame| {
                        layouts.draw(
                            frame,
                            frame.area(),
                            app,
                            app.panels.native_transcript(),
                            &mut hits,
                            &ui,
                        );
                        layouts.finish_frame(app.previous_session());
                    })
                    .unwrap();
                let cells = frame.buffer.content();
                let prompt = cells.iter().position(|cell| cell.symbol() == "0").unwrap();
                (
                    prompt,
                    cells.iter().any(|cell| cell.symbol() == "▀"),
                    hits.fill_history,
                )
            };
            let (before, false, Some(fill)) = draw(&app) else {
                panic!("expected a partial page")
            };
            assert!(matches!(
                app.dispatch(fill),
                Effect::Agent(Action::LoadHistory { .. })
            ));
            assert_eq!(draw(&app).0, before);
            let mut info = ItemInfo::message(ItemStatus::Completed);
            info.data = serde_json::json!({"images": [{"offset": 6,
                "thumbnail": {"columns": 1, "rows": 1, "rgba": "/wAA/w=="}}]})
            .into();
            app.update(Msg::Agent(AgentEvent::History {
                session,
                conversation,
                older: None,
                result: Ok(vec![HistoricalTurn {
                    prompt: "Show the palette".into(),
                    items: vec![ItemSnapshot {
                        id: "palette".into(),
                        info,
                        text: Some("Sample".into()),
                    }],
                    outcome: Outcome::Completed,
                }]),
            }));
            let (after, image, fill) = draw(&app);
            assert!(image && fill.is_none());
            assert_eq!(before, after);
            assert_eq!(draw(&app).0, before);
        }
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
                    layouts.finish_frame(app.previous_session());
                })
                .unwrap();
            let cached = &layouts.layouts.values().next().unwrap().turns;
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

    /// The first turn has no gap above it until an older one arrives.
    #[test]
    fn an_older_page_keeps_the_position_inside_a_wrapped_prompt() {
        use naive_client::{HistoricalTurn, ItemInfo, ItemSnapshot, Outcome};
        let mut app = history(1, Some("older".into()));
        let window = app.panels.transcript();
        let (ui, mut layouts) = (bundled(), Transcripts::default());
        let older = |app: &mut App, prompt: String| {
            let session = app.current().unwrap();
            let (session, conversation) = (session.id, session.conversation.clone().unwrap());
            app.load_older(session, 1);
            let command = ItemSnapshot {
                id: "command".into(),
                text: None,
                info: ItemInfo {
                    kind: "command".into(),
                    ..ItemInfo::message(ItemStatus::Completed)
                },
            };
            app.update(Msg::Agent(AgentEvent::History {
                session,
                conversation,
                older: Some("older".into()),
                result: Ok(vec![HistoricalTurn {
                    prompt,
                    items: vec![command],
                    outcome: Outcome::Completed,
                }]),
            }));
        };
        let mut top = |app: &App| {
            let mut term = Terminal::new(TestBackend::new(24, 4)).unwrap();
            term.draw(|frame| {
                let hits = &mut Hits::default();
                layouts.draw(frame, frame.area(), app, window, hits, &ui);
                layouts.finish_frame(None);
            })
            .unwrap();
            let row = |y| -> String {
                let cells = (0..24).map(|x| term.backend().buffer()[(x, y)].symbol());
                cells.collect()
            };
            row(0).trim().to_owned()
        };
        let prompt: String = (0..60).map(|n| format!("w{n:03} ")).collect();
        older(&mut app, prompt.clone());
        let session = app.current().unwrap().id;
        let anchor = Anchor {
            turn: 0,
            item: 0,
            offset: prompt.find("w018").unwrap() as u64 + 1,
        };
        app.dispatch(Command::Read {
            window,
            session,
            anchor: Some(anchor),
        });
        assert_eq!(top(&app).get(..4), Some("w018"));
        older(&mut app, "Earlier".into());
        assert_eq!(
            app.view_anchor(window, session),
            Some(Anchor { turn: 1, ..anchor })
        );
        assert_eq!(top(&app).get(..4), Some("w018"));
    }

    #[test]
    fn alternating_reuses_the_previous_viewport_and_releases_older_ones() {
        let mut app = history(100, None);
        let first = app.current().unwrap().id;
        let ui = bundled();
        let mut layouts = Transcripts::default();
        let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
        let mut render = |app: &App, layouts: &mut Transcripts| {
            terminal
                .draw(|frame| {
                    layouts.draw(
                        frame,
                        frame.area(),
                        app,
                        app.panels.native_transcript(),
                        &mut Hits::default(),
                        &ui,
                    );
                    layouts.finish_frame(app.previous_session());
                })
                .unwrap();
        };
        render(&app, &mut layouts);
        let rows = |layouts: &Transcripts| {
            layouts
                .layouts
                .iter()
                .find(|(key, _)| key.session == first)
                .map(|(_, transcript)| transcript.turns[&99].rows.as_ptr())
        };
        let cached = rows(&layouts).unwrap();
        app.open("/b".into());
        render(&app, &mut layouts);
        assert_eq!(rows(&layouts), Some(cached));
        app.dispatch(Command::Alternate);
        render(&app, &mut layouts);
        assert_eq!(rows(&layouts), Some(cached));
        app.dispatch(Command::Alternate);
        render(&app, &mut layouts);
        app.open("/c".into());
        render(&app, &mut layouts);
        assert!(rows(&layouts).is_none());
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
                    layouts.finish_frame(app.previous_session());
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
        let mut layout = Single::default();
        layout.refresh(&app, 0, 40, &ui);
        assert_eq!(layout.visible_rows().len(), 7);
        let reply = layout.visible_rows().last().unwrap().line.text.as_ptr();
        app.update(event(Change::Delta {
            item: "call".into(),
            text: "🍊".repeat(10000) + "\nfirst\nsecond\x1b\n",
        }));
        layout.refresh(&app, 0, 40, &ui);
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
        layout.refresh(&app, 0, 40, &ui);
        assert_eq!(layout.visible_rows().len(), 8);
        assert!(layout.rows[4].line.text.contains("failed"));
        assert_eq!(layout.rows[5].line.text, "error");
        assert_eq!(layout.rows[7].line.text, "response");
        assert_eq!(layout.rows[7].line.text.as_ptr(), reply);
    }

    /// The rows of turns that all have this prompt and item.
    fn turns(
        config: &str,
        count: usize,
        prompt: &str,
        item: impl Fn() -> naive_client::ItemSnapshot,
    ) -> impl Fn(usize, u16) -> Vec<Row> {
        use naive_client::{HistoricalTurn, Outcome};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("init.lua");
        let defaults = r#"require("naive.defaults").setup()"#;
        std::fs::write(&file, format!("{defaults}\n{config}")).unwrap();
        let source = naive_runtime::config::Source::Explicit(file);
        let ui = source.load().unwrap().runtime;
        let mut app = history(1, Some("older".into()));
        let session = app.current().unwrap();
        let (id, conversation) = (session.id, session.conversation.clone().unwrap());
        app.load_older(id, 1);
        app.update(Msg::Agent(AgentEvent::History {
            session: id,
            conversation,
            older: None,
            result: Ok((0..count)
                .map(|_| HistoricalTurn {
                    prompt: prompt.into(),
                    items: vec![item()],
                    outcome: Outcome::Completed,
                })
                .collect()),
        }));
        move |index, width| {
            let mut layout = Single::default();
            layout.refresh(&app, index, width, &ui);
            layout.layout.rows
        }
    }

    fn assert_ordered(rows: &[Row]) {
        for pair in rows.windows(2) {
            let place = |row: &Row| (row.anchor, row.line.text.clone());
            let (above, below) = (place(&pair[0]), place(&pair[1]));
            assert!(above.0 < below.0, "{above:?} {below:?}");
        }
    }

    #[test]
    fn rows_without_text_share_one_count_inside_a_message() {
        use naive_client::{ItemInfo, ItemSnapshot};
        let image = |offset: usize| {
            serde_json::json!({ "offset": offset, "thumbnail": {
                "columns": 1, "rows": 1, "rgba": "/wAA/w==", "width": 60, "height": 60,
            } })
        };
        let table = "| A | B |\n|---|---|\n| c | d |";
        let texts = [
            ("words".to_owned(), vec![]),
            (table.to_owned(), vec![]),
            (format!("{table}\n\nwords\n\n{table}\n"), vec![]),
            (format!("\n\n{table}"), vec![]),
            (format!("---\n\n> {}", table.replace('\n', "\n> ")), vec![]),
            ("![](a.png)".to_owned(), vec![image(10)]),
            (format!("![](a.png)\n\n{table}\n\n![](b.png)"), {
                vec![image(10), image(24 + table.len())]
            }),
        ];
        for (before, top, bottom, after) in [
            (0, 0, 0, 0),
            (1, 0, 0, 1),
            (0, 1, 1, 0),
            (0, 2, 3, 0),
            (2, 3, 0, 2),
            (255, 255, 255, 0),
        ] {
            let config = format!(
                r#"require("naive.transcript").formats.prompt = "markdown"
                for _, style in pairs(naive.transcript.blocks) do
                    style.before, style.top = {before}, {top}
                    style.bottom, style.after = {bottom}, {after}
                end"#
            );
            for (text, images) in &texts {
                let item = || {
                    let mut info = ItemInfo::message(ItemStatus::Completed);
                    if !images.is_empty() {
                        info.data = serde_json::json!({ "images": images }).into();
                    }
                    ItemSnapshot {
                        id: "reply".into(),
                        text: Some(text.clone()),
                        info,
                    }
                };
                let rows = turns(&config, 2, text, item);
                for width in [8, 20, 60] {
                    let (first, second) = (rows(0, width), rows(1, width));
                    assert_ordered(&first);
                    assert_ordered(&second);
                    // Only the first turn has no gap above. Nothing else moves.
                    let hidden = second.len() - first.len();
                    assert_eq!(hidden, before.max(after) - after);
                    for (a, b) in first.iter().zip(&second[hidden..]).skip(1) {
                        assert_eq!(
                            a.anchor,
                            Anchor {
                                turn: 0,
                                ..b.anchor
                            }
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn rows_without_text_stay_in_order_in_a_long_reply() {
        use naive_client::{ItemInfo, ItemSnapshot};
        let text = "A paragraph that wraps.\n\n| A | B |\n|---|---|\n| c | d |\n\n".repeat(20_000);
        assert!(text.len() > 1 << 20);
        let item = || ItemSnapshot {
            id: "reply".into(),
            text: Some(text.clone()),
            info: ItemInfo::message(ItemStatus::Completed),
        };
        let rows = turns("", 1, "Inspect", item)(0, 20);
        assert_ordered(&rows);
        let chunk = Rows {
            chunks: vec![(0, &rows)],
            len: rows.len(),
        };
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(chunk.position(row.anchor), index);
        }
    }

    #[test]
    fn the_last_rows_of_a_long_output_stay_in_order() {
        use naive_client::{ItemInfo, ItemSnapshot};
        let table = "\n\n| A | B |\n|---|---|\n| c | d |\n";
        let item = || ItemSnapshot {
            id: "call".into(),
            text: Some("word ".repeat(400) + table),
            info: ItemInfo {
                kind: "build".into(),
                title: "Build".into(),
                ..ItemInfo::message(ItemStatus::Failed)
            },
        };
        // A plugin can format any tool.
        let config = r#"require("naive.transcript").formats.build = "markdown""#;
        let rows = turns(config, 1, "Build it", item)(0, 40);
        assert_ordered(&rows);
        let tool: Vec<_> = rows.iter().filter(|row| row.anchor.item == 1).collect();
        // The heading, the last row of the table and its border.
        assert_eq!(tool.len(), 3);
        assert!(tool[2].anchor.is_filler());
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
                    data: serde_json::json!({"thumbnail": {"columns": 1, "rows": 1, "rgba": "/wAA/w=="}}).into(),
                },
                text: Some(id.into()),
            })
        };
        let ui = bundled();
        let mut full = Single::default();
        let mut custom = Single {
            custom: true,
            ..Default::default()
        };
        for (change, expected) in [
            (image("a"), Some(1)),
            (image("b"), Some(2)),
            (Change::Finished(Outcome::Interrupted), None),
        ] {
            app.update(Msg::Agent(AgentEvent::Turn {
                run: submission.run,
                change,
            }));
            full.refresh(&app, 0, 80, &ui);
            custom.refresh(&app, 0, 80, &ui);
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
        let mut layout = Single::default();
        app.update(thought(ItemStatus::Running, "Thinking…", ""));
        let current = app.current().unwrap();
        layout.refresh(&app, 0, 14, &ui);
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
        layout.refresh(&app, 0, 14, &ui);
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
        layout.refresh(&app, 0, 14, &ui);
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
        let Single {
            projection, layout, ..
        } = &mut layout;
        layout.project(&mut rows, &session.turns[0], 10, &expanded, &ui, projection);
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
        let mut layout = Single::default();
        let mut texts = |app: &App| -> Vec<String> {
            layout.refresh(app, 0, 40, &ui);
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
        let mut next = Single::default();
        next.refresh(&app, 1, 40, &ui);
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
