//! Frontend-independent workspace layout and visible document rows.
use naive_client::{App, ItemId, PanelId};
use std::rc::Rc;

mod conceal;
mod layout;
mod text;
mod theme;
pub mod vim;
pub use conceal::{Conceal, DraftCursor, DraftLayout};
pub use layout::{Bounds, Extent, Node, View};
pub use text::{
    BlockDelta, BlockKind, CellPosition, CellText, Cells, CodeBlock, DiffLine, Graphic, HtmlRows,
    MarkdownBlock, MarkdownBlocks, MarkdownMedia, MatchedMedia, MediaId, MediaSlot, PixelRow,
    Pixels, ResolvedBlock, Section, TAB, TextAction, TextRow, TextStyle, Thumbnail, Viewport,
    ansi_rows, highlight_rows, html_lines, html_rows, markdown_lines, markdown_lines_with_actions,
    markdown_rows, markdown_table_header, markdown_tail, parse_diff, wrap_spans,
};
pub use theme::{Paint, Theme};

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

#[derive(Clone, Copy)]
pub struct KeyPreview<'a> {
    pub prefix: &'a str,
    pub global: bool,
    pub text_mode: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectiveMode {
    Normal,
    Insert,
    Visual(naive_client::modal::Shape),
    Replace,
    Terminal,
}

impl EffectiveMode {
    pub fn current(app: &App) -> Self {
        use naive_client::Mode;
        match app.float().map_or(app.mode(), |f| f.mode) {
            Mode::Insert => Self::Insert,
            Mode::Terminal => Self::Terminal,
            Mode::Normal
                if app.float().is_none()
                    && let Some(list) = app.focused_list()
                    && list.anchor.is_some() =>
            {
                Self::Visual(list.shape)
            }
            Mode::Normal => Self::Normal,
        }
    }
}

/// The renderer asks for one snapshot at the actual viewport size.
pub trait Workspace {
    /// A minimal viewport obscures the split tree.
    fn cover(&mut self, app: &mut App);
    fn theme(&self) -> std::rc::Rc<Theme>;

    fn compose(&mut self, app: &mut App, width: u16, height: u16) -> &[Pane] {
        let mode = EffectiveMode::current(app);
        self.compose_with_titles(app, width, height, DraftCursor::Inactive, mode, &mut |_| {
            None
        })
    }

    fn compose_with_titles(
        &mut self,
        app: &mut App,
        width: u16,
        height: u16,
        cursor: DraftCursor,
        mode: EffectiveMode,
        title: &mut dyn FnMut(naive_client::ResourceId) -> Option<String>,
    ) -> &[Pane];

    /// Additional history needed to fill the last composed viewport.
    fn fill_history(&self, _app: &App) -> Option<naive_client::Command> {
        None
    }

    /// Focus of the active client, or None while no client is attached.
    fn set_focus(&mut self, _app: &mut App, _focus: Option<bool>) {}

    /// Pixels per cell of the terminal in use, if it draws images.
    fn set_cell(&mut self, _cell: Option<(u16, u16)>) {}

    /// Resolve pending previews and report visible non-embedded graphics without rebuilding layout.
    fn resolve_graphics(
        &mut self,
        _app: &mut App,
        _visible: &mut std::collections::BTreeMap<String, VisibleGraphic>,
    ) {
    }

    /// The dialog above the workspace. An invalid one closes itself.
    fn float(&mut self, app: &mut App, width: u16, height: u16) -> Option<FloatView>;

    /// Passive views in paint order and an optional delay until the next frame.
    fn passive_floats(
        &mut self,
        app: &mut App,
        width: u16,
        height: u16,
        prefix: Option<KeyPreview>,
    ) -> (Vec<FloatView>, Option<std::time::Duration>);
}

/// Visibility and pending resolution state of a non-embedded graphic in the current frame.
#[derive(Default)]
pub struct VisibleGraphic {
    /// Whether a visible strip needs its preview PNG resolved for native graphics output.
    pub pending: bool,
    /// Whether a visible strip is already presenting an animation frame for this graphic.
    pub animated: bool,
    /// Resolved preview graphic populated when `pending` is true.
    pub resolved: Option<std::sync::Arc<Graphic>>,
}

/// Painted in order, so a frame comes before the views inside it.
pub struct FloatView {
    pub bounds: Bounds,
    /// Darken the workspace behind this dialog.
    pub dim: bool,
    /// Highlight group that paints the surface.
    pub background: String,
    pub views: Vec<(Bounds, FloatNode)>,
    pub redraw_after: Option<std::time::Duration>,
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
    pub dim_with: Option<naive_client::PanelKey>,
}

#[derive(Clone)]
pub struct Pane {
    pub id: PanelId,
    pub bounds: Bounds,
    pub content: PaneContent,
}

#[derive(Clone)]
pub enum PaneContent {
    Text(StyledText),
    Document(DocumentView),
    Input(InputView),
    Panel,
}

impl Pane {
    pub fn input(&self) -> Option<&InputView> {
        match &self.content {
            PaneContent::Input(view) => Some(view),
            _ => None,
        }
    }

    pub fn document(&self) -> Option<&DocumentView> {
        match &self.content {
            PaneContent::Document(view) => Some(view),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<&StyledText> {
        match &self.content {
            PaneContent::Text(view) => Some(view),
            _ => None,
        }
    }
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
    pub controls: Vec<naive_client::InputAction>,
    pub conceal: std::rc::Rc<[Conceal]>,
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
pub struct DocumentView {
    pub background: Option<String>,
    pub left_inset: u16,
    pub right_inset: u16,
    pub top: usize,
    pub following: bool,
    pub drag_id: i64,
    pub generation: i64,
    /// Matches of a search stay marked until the next motion.
    pub searching: bool,
    pub selected: Option<ItemId>,
    pub rows: Vec<DocumentRow>,
    pub redraw_after: Option<std::time::Duration>,
}

#[derive(Clone)]
pub struct DocumentGutter {
    pub column: u16,
    pub width: u16,
    pub spans: Box<[Span]>,
}

#[derive(Clone)]
pub struct DocumentRow {
    pub background_start: u16,
    pub underlines: Vec<std::ops::Range<u16>>,
    pub extend: u16,
    pub gutters: Vec<DocumentGutter>,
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
    pub line: std::sync::Arc<str>,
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
    pub background: Option<String>,
    pub bold: bool,
    pub italic: bool,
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
