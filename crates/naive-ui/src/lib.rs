//! Frontend-independent workspace layout and visible list rows.
use naive_client::{App, ItemId, PanelId};
use std::rc::Rc;

mod activity;
mod conceal;
mod layout;
mod text;
mod theme;
pub mod vim;
pub use activity::Activity;
pub use conceal::{Conceal, DraftCursor, DraftLayout};
pub use layout::{Bounds, Extent, Node, View};
pub use text::{
    BlockDelta, BlockKind, CellPosition, CellText, Cells, DiffLine, Graphic, HtmlRows,
    MarkdownBlock, MarkdownBlocks, PixelRow, Pixels, ResolvedBlock, Section, TAB, TextAction,
    TextFormat, TextRow, TextStyle, Thumbnail, ToolBody, Viewport, highlight_rows, html_lines,
    html_rows, parse_diff,
};
pub use theme::{MessageStyle, Paint, Theme};

#[derive(Clone, Copy, Debug)]
pub struct Appearance {
    /// Blend inactive panel backgrounds toward the `dim` highlight, from 0 to 1.
    pub inactive_dim: f32,
    pub key_preview_delay: std::time::Duration,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            inactive_dim: 0.4,
            key_preview_delay: std::time::Duration::from_millis(300),
        }
    }
}

/// One turn in display order. Source zero refers to the original prompt.
pub enum TranscriptBlock {
    Item(usize),
    Text(Rc<TranscriptText>),
    /// Preformatted rows from a plugin. Each occupies one terminal line.
    Lines {
        id: usize,
        lines: Rc<[Line]>,
    },
    Fold {
        id: usize,
        summary: Rc<[Span]>,
        children: Vec<TranscriptBlock>,
    },
}

/// Text that Lua adds to a turn.
pub struct TranscriptText {
    pub id: usize,
    pub text: String,
    pub format: ToolBody,
    /// Color of a line on the left, if any.
    pub guide: Option<String>,
}

/// Which blocks a window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TranscriptView {
    /// The Lua state that numbers the functions below.
    pub runtime: u64,
    /// Pixel dimensions used to measure inline images.
    pub cell: Option<(u16, u16)>,
    /// Changes with the function that chooses the blocks.
    pub version: u64,
    /// Whether to ask Lua. Otherwise every item shows in its original order.
    pub custom: bool,
    /// Changes with the function that finds click targets. Zero without one.
    pub actions: u64,
    /// Whether that function only depends on the message, not on the window.
    pub shared_actions: bool,
}

/// A folded tool can preview the latest result while its turn is active.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolMode {
    Folded,
    LivePreview,
    Expanded,
}

#[derive(Clone, Copy)]
pub struct KeyPreview<'a> {
    pub prefix: &'a str,
    pub global: bool,
    pub text_mode: Option<&'static str>,
}

/// The renderer asks for one snapshot at the actual viewport size.
pub trait Workspace {
    /// A minimal viewport obscures the split tree.
    fn cover(&mut self, app: &mut App);
    fn theme(&self) -> std::rc::Rc<Theme>;

    fn compose(&mut self, app: &mut App, width: u16, height: u16) -> &[Pane] {
        self.compose_with_titles(app, width, height, DraftCursor::Inactive, &mut |_| None)
    }

    fn compose_with_titles(
        &mut self,
        app: &mut App,
        width: u16,
        height: u16,
        cursor: DraftCursor,
        title: &mut dyn FnMut(naive_client::ResourceId) -> Option<String>,
    ) -> &[Pane];

    /// Focus of the active client, or None while no client is attached.
    fn set_focus(&mut self, _app: &mut App, _focus: Option<bool>) {}

    /// Pixels per cell of the terminal in use, if it draws images.
    fn set_cell(&mut self, _cell: Option<(u16, u16)>) {}

    /// Resolve the missing previews in the visible rows without rebuilding the layout.
    fn resolve_graphics(
        &mut self,
        _app: &mut App,
        _visible: &mut std::collections::BTreeMap<String, Option<std::sync::Arc<Graphic>>>,
    ) {
    }

    /// The dialog above the workspace. An invalid one closes itself.
    fn float(&mut self, app: &mut App, width: u16, height: u16) -> Option<FloatView>;

    /// Passive views in paint order and an optional delay until the next frame.
    fn passive_floats(
        &self,
        app: &mut App,
        width: u16,
        height: u16,
        prefix: Option<KeyPreview>,
    ) -> (Vec<FloatView>, Option<std::time::Duration>);

    /// The blocks that a window shows. A new version invalidates cached turns.
    fn transcript_view(&self, window: PanelId) -> TranscriptView;

    /// Fixed, interactive lines below each conversation viewport.
    fn transcript_footer(
        &mut self,
        app: &App,
        window: PanelId,
        width: u16,
        height: u16,
    ) -> StyledText;

    fn transcript_blocks(
        &self,
        window: PanelId,
        turn: &naive_client::Turn,
        index: usize,
        width: u16,
    ) -> Vec<TranscriptBlock>;

    /// The blocks that Lua shows in place of an item, or none to draw it as usual.
    fn transcript_item(
        &self,
        turn: &naive_client::Turn,
        source: usize,
        width: u16,
    ) -> Option<Vec<TranscriptBlock>>;

    /// Describe a visible tool header. Bodies stay in the native text layout.
    fn transcript_summary(
        &self,
        item: &naive_client::Item,
        mode: ToolMode,
        width: u16,
    ) -> Option<Vec<Span>>;

    /// How to display the text of an item. Read once per revision.
    fn transcript_format(&self, kind: &str) -> TextFormat;

    /// Sorted, disjoint byte ranges in the original message.
    fn transcript_actions(&self, kind: &str, text: &str) -> Vec<TextAction>;

    /// Select a formatter without sending the output to Lua.
    fn transcript_body(&self, item: &naive_client::Item, mode: ToolMode, width: usize) -> ToolBody;
}

/// Painted in order, so a frame comes before the views inside it.
pub struct FloatView {
    pub bounds: Bounds,
    /// Darken the workspace behind this dialog.
    pub dim: bool,
    /// Highlight group that paints the surface.
    pub background: String,
    pub views: Vec<(Bounds, FloatNode)>,
}

/// The line of a frame. Every kind reserves the same cells for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Border {
    /// Leaves the cells blank around the labels.
    #[default]
    None,
    Single,
    Rounded,
    Double,
}

pub enum FloatNode {
    Image {
        thumbnail: std::sync::Arc<Thumbnail>,
        /// None fits the whole image in the view.
        viewport: Option<Viewport>,
        clickable: bool,
        scrollable: bool,
        draggable: bool,
    },
    Frame {
        title: Vec<Span>,
        /// Aligned to the right end of the title row.
        status: Vec<Span>,
        footer: Vec<Span>,
        style: String,
        border: Border,
    },
    /// A horizontal line that joins the borders around it.
    Rule,
    Text {
        lines: Vec<Line>,
        wrap: bool,
        /// Rows hidden above the view, or below it with `from_end`.
        offset: u16,
        from_end: bool,
        clickable: bool,
        scrollable: bool,
    },
    /// The dialog's only text field.
    Field { placeholder: String },
}

#[derive(Clone)]
pub struct Line {
    /// Image strips positioned in terminal columns relative to the line.
    pub graphics: Vec<(u16, std::sync::Arc<PixelRow>)>,
    pub spans: Vec<Span>,
    pub background: Option<String>,
}

#[derive(Clone, Default)]
pub struct StyledText {
    pub lines: Vec<Line>,
    pub clickable: Vec<bool>,
    pub redraw_after: Option<std::time::Duration>,
    /// The key of the view that this text dims with, such as the list below a heading.
    pub dim_with: Option<String>,
}

#[derive(Clone)]
pub struct Pane {
    pub text: Option<StyledText>,
    pub id: PanelId,
    pub bounds: Bounds,
    pub list: Option<List>,
    pub document: Option<DocumentView>,
    pub input: Option<InputView>,
}

#[derive(Clone, Default)]
pub struct InputView {
    pub vim: bool,
    pub placeholder: String,
    pub border: bool,
    pub background: Option<String>,
    pub margin_top: u8,
    pub padding: u8,
    pub top: u8,
    pub bottom: u8,
    pub footer: Option<Footer>,
    pub label: String,
    pub badge: Option<Span>,
    pub hint: String,
    pub controls: Vec<char>,
    pub completions: std::rc::Rc<[Completion]>,
    pub completion_hint: Vec<Span>,
    pub conceal: std::rc::Rc<[Conceal]>,
}

pub struct Completion {
    pub text: String,
    pub label: String,
    pub detail: String,
}

#[derive(Clone, Default)]
pub struct Footer {
    pub left: Vec<Span>,
    pub right: Vec<Span>,
    /// One entry per span, the left side first.
    pub clickable: Vec<bool>,
}

impl InputView {
    pub fn inset(&self) -> u16 {
        u16::from(self.border) * 2 + u16::from(self.padding)
    }

    pub fn extra_rows(&self) -> u16 {
        u16::from(self.margin_top)
            + u16::from(self.border) * 2
            + u16::from(self.top)
            + u16::from(self.bottom)
            + u16::from(self.footer.is_some())
    }
}

#[derive(Clone)]
pub struct List {
    pub heading: Option<String>,
    pub button: Option<String>,
    pub row_height: u16,
    pub rows: Vec<Row>,
    pub navigation: Option<Navigation>,
}

#[derive(Clone)]
pub struct Row {
    pub key: ItemId,
    pub background: Option<String>,
    pub lines: Vec<Line>,
    pub active: bool,
    /// Inside the visual selection.
    pub marked: bool,
    pub selection: Option<std::ops::Range<u16>>,
    pub cursor: Option<std::ops::Range<u16>>,
}

#[derive(Clone)]
pub struct DocumentView {
    pub background: Option<String>,
    pub margin: u16,
    pub top: usize,
    pub following: bool,
    pub drag_id: i64,
    pub generation: i64,
    /// Matches of a search stay marked until the next motion.
    pub searching: bool,
    pub navigation: Option<Navigation>,
    pub rows: Vec<DocumentRow>,
}

#[derive(Clone)]
pub struct DocumentRow {
    pub underlines: Vec<std::ops::Range<u16>>,
    pub extend: u16,
    pub key: ItemId,
    pub line: Line,
    pub selection: Option<std::ops::Range<u16>>,
    pub cursor: Option<std::ops::Range<u16>>,
    pub geometry: SourceRow,
    /// Search matches by row-relative columns with their highlight group.
    pub matches: Vec<(std::ops::Range<u16>, Rc<str>)>,
    /// Line-relative selection for rows with disjoint intervals.
    pub selected_bytes: Option<std::ops::Range<usize>>,
}

#[derive(Clone)]
pub struct SourceRow {
    pub drag_id: i64,
    /// Logical order across segments, independent of wrapping.
    pub number: usize,
    pub mapped: bool,
    pub generation: i64,
    pub revision: u64,
    pub item: std::sync::Arc<str>,
    pub line: String,
    pub byte: usize,
    /// One-based strip within a media line. All strips share byte zero.
    pub row_index: Option<usize>,
    /// Row-relative screen columns and half-open UTF-8 source intervals.
    pub cells: std::sync::Arc<[(std::ops::Range<usize>, std::ops::Range<usize>)]>,
}

#[derive(Clone, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub style: String,
    pub bold: bool,
    pub italic: bool,
}

/// These are keys in the displayed order, never indices into application data.
#[derive(Clone)]
pub struct Navigation {
    pub selected: ItemId,
    pub up: ItemId,
    pub down: ItemId,
    pub first: ItemId,
    pub last: ItemId,
    pub half_page_up: ItemId,
    pub half_page_down: ItemId,
    pub page_up: ItemId,
    pub page_down: ItemId,
}

impl Navigation {
    pub fn window(
        keys: &[ItemId],
        index: usize,
        capacity: usize,
        cursor_row: Option<usize>,
    ) -> Option<(Self, std::ops::Range<usize>)> {
        if capacity == 0 || keys.is_empty() {
            return None;
        }
        let index = index.min(keys.len() - 1);
        let up = |step| keys[index.saturating_sub(step)].clone();
        let down = |step| keys[index.saturating_add(step).min(keys.len() - 1)].clone();
        let half = (capacity / 2).max(1);
        let start = index
            .saturating_sub(cursor_row.unwrap_or(capacity / 2).min(capacity - 1))
            .min(keys.len().saturating_sub(capacity));
        Some((
            Self {
                selected: keys[index].clone(),
                up: up(1),
                down: down(1),
                first: keys[0].clone(),
                last: keys[keys.len() - 1].clone(),
                half_page_up: up(half),
                half_page_down: down(half),
                page_up: up(capacity),
                page_down: down(capacity),
            },
            start..(start + capacity).min(keys.len()),
        ))
    }
}

/// Byte offsets and visible slices shared by draft measurement and painting.
/// Reserve one cell for the caret. Preserve empty lines, including a final one.
pub fn draft_rows(text: &str, columns: u16) -> impl Iterator<Item = (usize, &str)> {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;
    let width = usize::from(columns.saturating_sub(1).max(1));
    let mut glyphs = text.grapheme_indices(true).peekable();
    let mut begin = Some(0);
    std::iter::from_fn(move || {
        let start = begin.take()?;
        let mut cells = 0;
        while let Some(&(i, g)) = glyphs.peek() {
            if g == "\n" {
                glyphs.next();
                begin = Some(i + 1);
                return Some((start, &text[start..i]));
            }
            cells += g.width();
            if i > start && cells > width {
                begin = Some(i);
                return Some((start, &text[start..i]));
            }
            glyphs.next();
        }
        Some((start, &text[start..]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_jumps_use_display_order_and_clamp_to_the_ends() {
        let keys = ["z", "a", "y", "b", "x", "c"].map(|s| ItemId::Text(s.into()));
        let (nav, visible) = Navigation::window(&keys, 2, 4, None).unwrap();
        assert_eq!(visible, 0..4);
        assert_eq!(nav.first, keys[0]);
        assert_eq!(nav.last, keys[5]);
        assert_eq!(nav.half_page_up, keys[0]);
        assert_eq!(nav.half_page_down, keys[4]);
        assert_eq!(nav.page_up, keys[0]);
        assert_eq!(nav.page_down, keys[5]);

        let (nav, _) = Navigation::window(&keys, 2, 1, None).unwrap();
        assert_eq!(nav.half_page_up, nav.up);
        assert_eq!(nav.half_page_down, nav.down);
        assert!(Navigation::window(&keys, 0, 0, None).is_none());
        assert!(Navigation::window(&[], 0, 4, None).is_none());
    }
}
