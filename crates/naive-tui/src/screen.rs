//! One composed screen, shown by any number of outer terminals. The layout has
//! a single size because a PTY can only have one.
use std::{convert::Infallible, io, path::PathBuf, sync::Arc};

use crossterm::{
    cursor::{Hide, MoveTo, SetCursorStyle, Show},
    event::{Event, MouseEventKind},
    queue,
    terminal::{BeginSynchronizedUpdate, Clear, ClearType as Erase, EndSynchronizedUpdate},
};
use ratatui::{
    Frame, Terminal,
    backend::{Backend, ClearType, WindowSize},
    buffer::{Buffer, Cell},
    layout::{Position, Rect, Size},
};
use tokio::sync::{mpsc, oneshot, watch};

use crate::decoration::{self, Decorated, Decorations};

pub type ClientId = u64;

pub enum Farewell {
    Bye(String),
    Restart(PathBuf, Option<String>),
}

/// A terminal attached to this workspace.
pub struct View {
    pub size: Size,
    /// Pixels per cell, if this terminal draws images.
    pub cell: Option<(u16, u16)>,
    /// Where the user ran `naive`. Relative paths start here.
    pub directory: PathBuf,
    pub notice: Option<String>,
    /// Text for the clipboard of this terminal.
    pub clipboard: mpsc::Sender<String>,
    /// Ends the connection with a farewell. Dropping it means the workspace stopped.
    pub close: oneshot::Sender<Farewell>,
}

pub enum Input {
    Attach(ClientId, View),
    Event(ClientId, Event),
    /// The font changed. A resize event follows if the grid did too.
    Cell(ClientId, Option<(u16, u16)>),
    Detach(ClientId),
}

/// What a frame needs from the outer terminal besides its cells.
#[derive(Default)]
pub(crate) struct Extras {
    pub terminal_keys: bool,
    pub cursor_shape: Option<SetCursorStyle>,
    pub decorations: Vec<Decorated>,
    pub graphics: Vec<crate::graphics::Strip>,
    pub covered: Vec<crate::graphics::Strip>,
}

/// A finished frame. Each client compares it with what its terminal shows.
#[derive(Default)]
pub struct Picture {
    graphics: Vec<crate::graphics::Strip>,
    covered: Vec<crate::graphics::Strip>,
    buffer: Buffer,
    sampled: std::sync::OnceLock<Buffer>,
    cursor: Option<Position>,
    /// None leaves the shape to the user's terminal.
    cursor_shape: Option<SetCursorStyle>,
    decorations: Decorations,
    /// An embedded program has the keyboard, so escape codes must be unambiguous.
    pub terminal_keys: bool,
}

impl Picture {
    /// Embedded images may need encoding or resizing before the next upload.
    pub fn has_embedded_images(&self) -> bool {
        self.graphics
            .iter()
            .any(crate::graphics::Strip::is_embedded)
    }

    pub fn buffer(&self) -> &Buffer {
        if let [strip] = self.graphics.as_slice()
            && strip.deferred()
        {
            return self.sampled.get_or_init(|| {
                let mut buffer = self.buffer.clone();
                strip.draw_deferred(&mut buffer);
                buffer
            });
        }
        &self.buffer
    }

    fn source(&self, area: Rect, cell: Option<(u16, u16)>) -> &Buffer {
        if let [strip] = self.graphics.as_slice()
            && strip.deferred()
            && !strip.can_place(area, cell)
        {
            return self.buffer();
        }
        &self.buffer
    }

    /// Headless capture with the same image placements as a graphics client.
    pub fn native(&self, cell: (u16, u16)) -> (Self, Vec<crate::NativeImage>) {
        let mut grid = Self {
            buffer: self.buffer.clone(),
            cursor: self.cursor,
            ..Default::default()
        };
        if let [strip] = self.graphics.as_slice()
            && strip.deferred()
            && !strip.can_place(grid.buffer.area, Some(cell))
        {
            strip.draw_deferred(&mut grid.buffer);
        }
        if cell.0 == 0 || cell.1 == 0 {
            return (grid, vec![]);
        }
        let images = crate::graphics::layers(&self.graphics, &mut grid.buffer, cell);
        (grid, images)
    }

    pub fn cursor(&self) -> Option<Position> {
        self.cursor
    }
}

/// Compose frames without a terminal. Ratatui already keeps the cells, so this
/// backend only answers for the size and remembers the cursor.
#[derive(Default)]
struct Canvas {
    size: Size,
    cursor: Position,
    visible: bool,
}

impl Backend for Canvas {
    type Error = Infallible;

    fn draw<'a, I>(&mut self, _: I) -> Result<(), Infallible>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        Ok(())
    }

    fn hide_cursor(&mut self) -> Result<(), Infallible> {
        self.visible = false;
        Ok(())
    }

    fn show_cursor(&mut self) -> Result<(), Infallible> {
        self.visible = true;
        Ok(())
    }

    fn get_cursor_position(&mut self) -> Result<Position, Infallible> {
        Ok(self.cursor)
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> Result<(), Infallible> {
        self.cursor = position.into();
        Ok(())
    }

    fn clear(&mut self) -> Result<(), Infallible> {
        Ok(())
    }

    fn clear_region(&mut self, _: ClearType) -> Result<(), Infallible> {
        Ok(())
    }

    fn size(&self) -> Result<Size, Infallible> {
        Ok(self.size)
    }

    fn window_size(&mut self) -> Result<WindowSize, Infallible> {
        Ok(WindowSize {
            columns_rows: self.size,
            pixels: Size::ZERO,
        })
    }

    fn flush(&mut self) -> Result<(), Infallible> {
        Ok(())
    }
}

pub(crate) struct Screen {
    terminal: Terminal<Canvas>,
    pictures: watch::Sender<Arc<Picture>>,
    views: Vec<(ClientId, View)>,
}

impl Screen {
    pub fn new() -> Self {
        let Ok(terminal) = Terminal::new(Canvas {
            size: Size::new(80, 24),
            ..Default::default()
        });
        Self {
            terminal,
            pictures: watch::channel(Arc::default()).0,
            views: Vec::new(),
        }
    }

    pub fn pictures(&self) -> watch::Receiver<Arc<Picture>> {
        self.pictures.subscribe()
    }

    pub fn size(&self) -> Size {
        self.terminal.backend().size
    }

    pub fn is_empty(&self) -> bool {
        self.views.is_empty()
    }

    /// The terminal that sent the latest input.
    pub fn latest(&self) -> Option<&View> {
        self.views.last().map(|(_, view)| view)
    }

    /// The scale for the shared layout. The placeholder for terminals that hide
    /// their pixel size only has an aspect ratio.
    pub fn cell(&self) -> Option<(u16, u16)> {
        self.latest()?.cell.filter(|&(w, h)| w > 1 && h > 2)
    }

    pub fn has_graphics(&self) -> bool {
        self.views.iter().any(|(_, view)| view.cell.is_some())
    }

    /// Whether every terminal that draws images has the cells of the layout.
    /// Pixels then land in the same place on all of them.
    pub fn shares_cells(&self) -> bool {
        let cell = self.cell();
        let mut cells = self.views.iter().filter_map(|(_, view)| view.cell);
        cells.all(|other| Some(other) == cell)
    }

    /// Return whether the layout uses this size.
    pub fn set_cell(&mut self, id: ClientId, cell: Option<(u16, u16)>) -> bool {
        if let Some((_, view)) = self.views.iter_mut().find(|(other, _)| *other == id) {
            view.cell = cell;
        }
        self.is_latest(id)
    }

    pub fn is_latest(&self, id: ClientId) -> bool {
        self.views.last().is_some_and(|(latest, _)| *latest == id)
    }

    pub fn attach(&mut self, id: ClientId, view: View) {
        self.views.push((id, view));
        self.fit();
    }

    /// Return the view when it was still attached.
    pub fn detach(&mut self, id: ClientId) -> Option<View> {
        let index = self.views.iter().position(|(other, _)| *other == id)?;
        let (_, view) = self.views.remove(index);
        self.fit();
        Some(view)
    }

    pub fn detach_latest(&mut self) -> Option<View> {
        let id = self.views.last()?.0;
        self.detach(id)
    }

    /// Account for who sent an event. Return the event if it applies to the
    /// current layout, and whether the layout has to change first.
    pub fn accept(&mut self, id: ClientId, event: Event) -> (Option<Event>, bool) {
        let Some(index) = self.views.iter().position(|(other, _)| *other == id) else {
            return (None, false);
        };
        let latest = index + 1 == self.views.len();
        if let Event::Resize(width, height) = event {
            self.views[index].1.size = Size::new(width, height);
            return (None, latest && self.fit());
        }
        if latest {
            return (Some(event), false);
        }
        if matches!(event, Event::FocusGained | Event::FocusLost)
            || matches!(event, Event::Mouse(m) if m.kind == MouseEventKind::Moved)
        {
            return (None, false);
        }
        self.views[index..].rotate_left(1);
        let resized = self.fit();
        let stale = resized && matches!(event, Event::Mouse(_));
        ((!stale).then_some(event), resized)
    }

    fn fit(&mut self) -> bool {
        let Some(size) = self.latest().map(|view| view.size) else {
            return false;
        };
        let changed = self.size() != size;
        self.terminal.backend_mut().size = size;
        changed
    }

    pub fn draw(&mut self, render: impl FnOnce(&mut Frame) -> Extras) {
        let mut extras = Extras::default();
        let Ok(frame) = self.terminal.draw(|frame| {
            extras = render(frame);
            if let [strip] = extras.graphics.as_mut_slice()
                && strip.deferred()
                && !self
                    .views
                    .iter()
                    .all(|(_, v)| strip.can_place(Rect::from((Position::ORIGIN, v.size)), v.cell))
            {
                strip.flush_samples(frame.buffer_mut());
            }
        });
        let buffer = frame.buffer.clone();
        let canvas = self.terminal.backend();
        self.pictures.send_replace(Arc::new(Picture {
            decorations: decoration::visible(extras.decorations, &buffer),
            buffer,
            cursor: canvas.visible.then_some(canvas.cursor),
            cursor_shape: extras.cursor_shape,
            terminal_keys: extras.terminal_keys,
            graphics: extras.graphics,
            covered: extras.covered,
            sampled: Default::default(),
        }));
    }
}

/// What one outer terminal currently shows.
#[derive(Default)]
pub struct Painter {
    graphics: crate::graphics::Graphics,
    shown: Buffer,
    scratch: Buffer,
    cursor: Option<Position>,
    cursor_shape: Option<SetCursorStyle>,
    decorations: Decorations,
}

impl Painter {
    pub fn new(kitty_cell: Option<(u16, u16)>) -> Self {
        Self {
            graphics: crate::graphics::Graphics::new(kitty_cell),
            ..Self::default()
        }
    }

    pub fn set_cell(&mut self, kitty_cell: Option<(u16, u16)>) {
        self.graphics.set_cell(kitty_cell);
    }

    /// Distinct native images placed by the last paint, excluding cached uploads.
    pub fn visible_images(&self) -> usize {
        self.graphics.visible_images()
    }

    /// Bytes that turn the current contents into this picture, cropped to `size`.
    pub fn paint(&mut self, picture: &Picture, size: Size) -> io::Result<Vec<u8>> {
        let area = Rect::from((Position::ORIGIN, size));
        let cursor = picture.cursor.filter(|cursor| area.contains(*cursor));
        let mut out = Vec::with_capacity(256);
        queue!(out, BeginSynchronizedUpdate)?;
        let start = out.len();
        let resized = self.shown.area != area;
        if resized {
            self.shown = Buffer::empty(area);
            self.cursor = None;
            self.decorations.clear();
            queue!(out, Hide)?;
            if !self.graphics.has_active_uploads() {
                queue!(out, Clear(Erase::All))?;
            } else {
                queue!(out, MoveTo(0, 0), Clear(Erase::FromCursorDown))?;
            }
        }
        let before = out.len();
        let direct = picture.buffer.area == area
            && picture.graphics.is_empty()
            && picture.covered.is_empty();
        if !direct {
            crop_into(
                picture.source(area, self.graphics.cell()),
                area,
                &mut self.scratch,
            );
        }
        self.graphics.paint(
            &picture.graphics,
            &picture.covered,
            &mut self.scratch,
            resized,
            &mut out,
        )?;
        let next = if direct {
            &picture.buffer
        } else {
            &self.scratch
        };
        let moved = decoration::paint(
            &mut out,
            (&self.shown, &self.decorations),
            (next, &picture.decorations),
        )?;
        if !direct {
            std::mem::swap(&mut self.shown, &mut self.scratch);
        } else if moved || resized {
            self.shown.area = area;
            self.shown.content.clone_from(&picture.buffer.content);
        }
        let placed = out.len() != before;
        if moved || placed || cursor != self.cursor {
            match cursor {
                Some(at) => queue!(out, MoveTo(at.x, at.y), Show)?,
                None => queue!(out, Hide)?,
            }
        }
        if cursor.is_some() && self.cursor_shape != picture.cursor_shape {
            self.cursor_shape = picture.cursor_shape;
            let shape = self.cursor_shape;
            queue!(out, shape.unwrap_or(SetCursorStyle::DefaultUserShape))?;
        }
        self.decorations.clone_from(&picture.decorations);
        self.cursor = cursor;
        if out.len() == start {
            return Ok(Vec::new());
        }
        queue!(out, EndSynchronizedUpdate)?;
        Ok(out)
    }
}

fn crop_into(source: &Buffer, area: Rect, dest: &mut Buffer) {
    use unicode_width::UnicodeWidthStr;
    if source.area == area {
        dest.area = area;
        dest.content.clone_from(&source.content);
        return;
    }
    if dest.area != area {
        *dest = Buffer::empty(area);
    } else {
        dest.reset();
    }
    let shared = source.area.intersection(area);
    for position in shared.positions() {
        let cell = &source[position];
        dest[position] = cell.clone();
        if usize::from(position.x) + cell.symbol().width() > usize::from(area.width) {
            dest[position].set_symbol(" ");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent};
    use ghostty_vt::{Terminal as Emulator, TerminalOptions};

    fn view(width: u16, height: u16) -> View {
        View {
            size: Size::new(width, height),
            cell: None,
            directory: "/".into(),
            notice: None,
            clipboard: mpsc::channel(1).0,
            close: oneshot::channel().0,
        }
    }

    fn image_frame(
        screen: &mut Screen,
        image: &Arc<naive_ui::Thumbnail>,
        zoom: Option<f64>,
        center: f64,
    ) -> Arc<Picture> {
        use naive_client::{Bounds, Float, Mode};
        use naive_ui::{FloatNode, FloatView, Viewport};
        let bounds = Bounds {
            x: 2,
            y: 1,
            width: screen.size().width - 4,
            height: screen.size().height - 2,
        };
        let node = FloatNode::Image {
            thumbnail: Arc::clone(image),
            viewport: zoom.map(|zoom| Viewport {
                size: image.size,
                zoom,
                center: (center, 0.5),
                cell: image.cell,
            }),
            clickable: true,
            scrollable: true,
            draggable: true,
        };
        screen.draw(|frame| {
            let dialog = crate::float::draw(
                frame,
                crate::float::Layer::Active(&Float::new(Mode::Normal, String::new(), vec![])),
                &FloatView {
                    bounds,
                    dim: true,
                    background: "float".into(),
                    views: vec![(bounds, node)],
                },
                &mut Default::default(),
                &crate::palette::Palette(Default::default()),
            );
            Extras {
                graphics: dialog.graphics,
                ..Default::default()
            }
        });
        screen.pictures().borrow().clone()
    }

    fn thumbnail() -> naive_ui::Thumbnail {
        let mut thumb = naive_ui::Thumbnail::new(b"/wAA/wAA//8=", 2, 1, 2, 1).unwrap();
        thumb.size = (1000, 500);
        thumb.cell = (9, 18);
        thumb.graphic = Some(Arc::new(naive_ui::Graphic {
            key: "test".into(),
            width: 1000,
            height: 500,
            data: "cG5n".into(),
            ..Default::default()
        }));
        thumb
    }

    #[test]
    fn native_frames_skip_text_until_a_reader_needs_it() {
        let mut screen = Screen::new();
        let image = Arc::new(thumbnail());
        let cell = Some(image.cell);
        screen.attach(
            1,
            View {
                cell,
                ..view(64, 24)
            },
        );
        let mut native = Painter::new(cell);
        let mut control = Painter::new(cell);
        for (width, zoom, x) in [(64, None, 0.5), (48, Some(1.), 0.5), (48, Some(2.), 0.7)] {
            screen.accept(1, Event::Resize(width, 24));
            let size = screen.size();
            let picture = image_frame(&mut screen, &image, zoom, x);
            assert!(!picture.buffer.content.iter().any(|c| c.symbol() == "▀"));
            let bytes = native.paint(&picture, size).unwrap();
            assert_eq!(native.visible_images(), 1);
            screen.attach(2, view(width, 24));
            let mixed = image_frame(&mut screen, &image, zoom, x);
            assert!(mixed.buffer.content.iter().any(|c| c.symbol() == "▀"));
            assert_eq!(bytes, control.paint(&mixed, size).unwrap());
            for cell in [(9, 18), (12, 16)] {
                let (grid, layers) = picture.native(cell);
                let (expected, reference) = mixed.native(cell);
                assert_eq!(grid.buffer(), expected.buffer());
                assert_eq!(layers.len(), 1);
                assert_eq!(layers[0].source, reference[0].source);
                assert_eq!(layers[0].destination, reference[0].destination);
                assert!(Arc::ptr_eq(
                    &layers[0].png,
                    &image.graphic.as_ref().unwrap().data
                ));
            }
            assert!(picture.sampled.get().is_none());
            assert_eq!(picture.buffer(), mixed.buffer());
            assert!(std::ptr::eq(picture.buffer(), picture.buffer()));
            assert_eq!(picture.native((0, 0)).0.buffer(), mixed.buffer());
            assert_eq!(
                Painter::default().paint(&picture, size).unwrap(),
                Painter::default().paint(&mixed, size).unwrap()
            );
            screen.detach(2);
        }
        screen.draw(|_| Extras::default());
        assert_eq!(Arc::strong_count(&image), 1);
    }

    #[test]
    fn samples_survive_client_changes_and_unavailable_images() {
        let mut screen = Screen::new();
        let image = Arc::new(thumbnail());
        screen.attach(1, view(64, 24));
        let text = image_frame(&mut screen, &image, None, 0.5);
        screen.set_cell(1, Some(image.cell));
        let native = image_frame(&mut screen, &image, None, 0.5);
        assert_ne!(native.buffer, text.buffer);
        let mut painter = Painter::new(Some(image.cell));
        painter.paint(&native, screen.size()).unwrap();
        painter.set_cell(None);
        let plain = painter.paint(&native, screen.size()).unwrap();
        assert!(String::from_utf8(plain).unwrap().contains('▀'));
        assert_eq!(native.buffer(), &text.buffer);
        screen.attach(
            2,
            View {
                cell: Some((12, 16)),
                ..view(64, 24)
            },
        );
        assert_eq!(
            image_frame(&mut screen, &image, None, 0.5).buffer,
            native.buffer
        );
        screen.accept(1, Event::Resize(2, 1));
        assert_eq!(
            image_frame(&mut screen, &image, None, 0.5).buffer,
            text.buffer
        );
        screen.detach(1);
        let mut unavailable = thumbnail();
        unavailable.graphic = None;
        assert_eq!(
            image_frame(&mut screen, &Arc::new(unavailable), None, 0.5).buffer,
            text.buffer
        );
        let mut large = thumbnail();
        Arc::get_mut(large.graphic.as_mut().unwrap()).unwrap().data =
            "a".repeat((32 << 20) + 1).into();
        let over = image_frame(&mut screen, &Arc::new(large), None, 0.5);
        assert_eq!(over.buffer, text.buffer);
        assert!(over.native(image.cell).1.is_empty());
    }

    fn key() -> Event {
        Event::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE))
    }

    fn mouse(kind: MouseEventKind) -> Event {
        Event::Mouse(MouseEvent {
            kind,
            column: 1,
            row: 1,
            modifiers: KeyModifiers::NONE,
        })
    }

    fn text(term: &Emulator) -> String {
        use ghostty_vt::fmt::{Formatter, FormatterOptions};
        let mut bytes = Vec::new();
        Formatter::new(term, FormatterOptions::new().with_trim(true))
            .unwrap()
            .format_to(&mut bytes)
            .unwrap();
        let text = String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
        text.trim_end().into()
    }

    fn emulator(cols: u16, rows: u16) -> Emulator {
        Emulator::new(TerminalOptions {
            cols,
            rows,
            ..Default::default()
        })
        .unwrap()
    }

    #[test]
    fn the_most_recently_used_terminal_sets_the_size() {
        let mut screen = Screen::new();
        screen.attach(1, view(100, 30));
        screen.attach(2, view(60, 20));
        assert_eq!(screen.size(), Size::new(60, 20));

        assert_eq!(
            screen.accept(1, mouse(MouseEventKind::Moved)),
            (None, false)
        );
        assert_eq!(screen.accept(1, Event::Resize(90, 30)), (None, false));
        assert_eq!(screen.size(), Size::new(60, 20));

        assert_eq!(screen.accept(1, key()), (Some(key()), true));
        assert_eq!(screen.size(), Size::new(90, 30));
        let click = mouse(MouseEventKind::Down(MouseButton::Left));
        assert_eq!(screen.accept(2, click.clone()), (None, true));
        assert_eq!(screen.accept(2, click.clone()), (Some(click), false));

        screen.detach_latest().unwrap();
        assert_eq!(screen.size(), Size::new(90, 30));
        assert!(screen.detach(2).is_none());
        assert_eq!(screen.accept(2, key()), (None, false));

        screen.detach(1).unwrap();
        assert!(screen.is_empty());
        assert_eq!(screen.size(), Size::new(90, 30));
    }

    #[test]
    fn the_cursor_shape_changes_alone_and_returns_to_the_users_default() {
        let mut screen = Screen::new();
        let pictures = screen.pictures();
        let size = Size::new(12, 3);
        screen.attach(1, view(12, 3));
        let mut painter = Painter::default();
        let mut paint = |visible: bool, shape| {
            screen.draw(|frame| {
                if visible {
                    frame.set_cursor_position((0, 0));
                }
                Extras {
                    cursor_shape: shape,
                    ..Extras::default()
                }
            });
            let picture = pictures.borrow().clone();
            String::from_utf8(painter.paint(&picture, size).unwrap()).unwrap()
        };
        use SetCursorStyle::{SteadyBar, SteadyBlock};
        assert!(!paint(true, None).contains(" q"));
        assert!(paint(true, Some(SteadyBar)).contains("\x1b[6 q"));
        assert!(paint(true, Some(SteadyBar)).is_empty());
        assert!(paint(true, Some(SteadyBlock)).contains("\x1b[2 q"));
        assert!(!paint(false, None).contains(" q"));
        assert!(paint(true, None).contains("\x1b[0 q"));
    }

    #[test]
    fn links_and_underline_styles_reach_the_outer_terminal() {
        use crate::decoration::Decoration;
        use ratatui::style::Stylize;
        let mut screen = Screen::new();
        let pictures = screen.pictures();
        let size = Size::new(12, 1);
        screen.attach(1, view(12, 1));
        let mut painter = Painter::default();
        let mut paint = |text: &'static str, underline, link: Option<&str>| {
            let decorations = (0..2).map(|x| Decorated {
                at: Position::new(x, 0),
                symbol: "ab"[usize::from(x)..][..1].into(),
                decoration: Decoration {
                    underline,
                    link: link.map(Into::into),
                },
            });
            let decorations = decorations.collect();
            screen.draw(|frame| {
                frame.render_widget(text.underlined(), frame.area());
                Extras {
                    decorations,
                    ..Extras::default()
                }
            });
            let picture = pictures.borrow().clone();
            String::from_utf8(painter.paint(&picture, size).unwrap()).unwrap()
        };
        let bytes = paint("abc", 3, Some("https://a.b"));
        let (link, rest) = bytes.split_once("\x1b]8;;https://a.b\x1b\\").unwrap();
        assert!(!link.contains('a'));
        let (linked, rest) = rest.split_once("\x1b]8;;\x1b\\").unwrap();
        assert!(linked.contains("\x1b[4:3m") && linked.contains("ab"));
        assert!(rest.contains('c') && !rest.contains("4:3"));
        assert_eq!(paint("abc", 3, Some("https://a.b")), "");
        let bytes = paint("abc", 0, None);
        assert!(bytes.contains("ab") && !bytes.contains("]8;;"));
        let bytes = paint("xbc", 3, None);
        assert_eq!(bytes.matches("4:3").count(), 1);
    }

    #[test]
    fn resize_replaces_all_placements_without_losing_pixels_or_leaving_text() {
        use crate::graphics::{Embedded, Frame, Strip};
        use ghostty_vt::{RenderState, render::ImageIterator};
        use naive_ui::Pixels;

        let mut term = emulator(24, 8);
        term.set_kitty_image_storage_limit(4 << 20).unwrap();
        term.vt_write(b"\x1b[?1049h");
        let mut state = RenderState::new().unwrap();
        let mut images = ImageIterator::new().unwrap();
        let pixels = Arc::new([255, 0, 0, 255].repeat(8 * 16));
        let image = Arc::new(Frame::new(
            "tile".into(),
            (8, 16),
            Pixels::Rgba,
            pixels.clone(),
        ));
        let mut painter = Painter::new(Some((8, 16)));
        for (width, height, right) in [(24, 8, 21), (12, 4, 9), (18, 6, 9), (24, 8, 21)] {
            term.resize(width, height, 8, 16).unwrap();
            let area = Rect::new(0, 0, width, height);
            let mut picture = Picture {
                buffer: Buffer::empty(area),
                ..Picture::default()
            };
            picture.buffer[(0, 0)].set_symbol("A");
            if width == 24 {
                picture.buffer[(3, 0)].set_symbol("B");
            }
            for x in [1, right] {
                let placed = Embedded {
                    at: (x, 1),
                    offset: (0, 0),
                    size: (8, 16),
                    source: [0, 0, 8, 16],
                    cell: (8, 16),
                    z: 0,
                };
                picture
                    .graphics
                    .push(Strip::embedded(image.clone(), area, placed).unwrap());
            }
            let first = painter.visible_images() == 0;
            let bytes = painter.paint(&picture, area.as_size()).unwrap();
            let commands = std::str::from_utf8(&bytes).unwrap();
            assert_eq!(commands.contains("a=t,"), first);
            assert_eq!(commands.matches("a=p,").count(), 2);
            term.vt_write(&bytes);
            assert_eq!(text(&term), if width == 24 { "A  B" } else { "A" });
            let uploaded = term.kitty_graphics().unwrap().image(1).unwrap();
            assert_eq!(uploaded.data().unwrap(), pixels.as_slice());
            let snapshot = state.update(&term).unwrap();
            let mut visible = images.update(&snapshot).unwrap();
            let mut positions = Vec::new();
            while let Some(placement) = visible.next() {
                let p = placement.unwrap();
                assert_eq!(p.image_id, 1);
                positions.push((p.viewport_col, p.viewport_row));
            }
            positions.sort_unstable();
            assert_eq!(positions, [(1, 1), (right, 1)]);
            assert!(painter.paint(&picture, area.as_size()).unwrap().is_empty());
        }
        let blank = Picture {
            buffer: Buffer::empty(Rect::new(0, 0, 24, 8)),
            ..Picture::default()
        };
        term.vt_write(&painter.paint(&blank, Size::new(24, 8)).unwrap());
        assert!(term.kitty_graphics().unwrap().image(1).is_none());
        let snapshot = state.update(&term).unwrap();
        assert!(images.update(&snapshot).unwrap().next().is_none());
    }

    #[test]
    fn covered_previews_keep_pixels_without_placements_across_resize() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use ghostty_vt::{RenderState, render::ImageIterator};
        use naive_ui::{Graphic, PixelRow, Pixels};

        let mut term = emulator(24, 8);
        term.set_kitty_image_storage_limit(4 << 20).unwrap();
        term.vt_write(b"\x1b[?1049h");
        let mut state = RenderState::new().unwrap();
        let mut images = ImageIterator::new().unwrap();
        let mut painter = Painter::new(Some((8, 16)));
        let mut picture = Picture::default();
        for x in 1..=6 {
            let row = PixelRow {
                cells: vec![[[0; 4]; 2]].into(),
                graphic: Some(Arc::new(Graphic {
                    key: x.to_string(),
                    width: 1,
                    height: 1,
                    pixels: Pixels::Rgba,
                    data: STANDARD.encode([x as u8, 0, 0, 255]).into(),
                })),
                index: 0,
                count: 1,
                cell: (8, 16),
            };
            crate::graphics::record(&mut picture.graphics, Rect::new(x, 1, 1, 1), &row);
        }
        for (step, (width, covered)) in
            [(24, false), (24, true), (12, true), (12, false), (12, true)]
                .into_iter()
                .enumerate()
        {
            term.resize(width, 8, 8, 16).unwrap();
            picture.buffer = Buffer::empty(Rect::new(0, 0, width, 8));
            if covered {
                picture.covered.append(&mut picture.graphics);
                picture.buffer[(1, 1)].set_symbol("P");
            } else {
                picture.graphics.append(&mut picture.covered);
            }
            let size = picture.buffer.area.as_size();
            let bytes = painter.paint(&picture, size).unwrap();
            let commands = std::str::from_utf8(&bytes).unwrap();
            assert_eq!(
                commands.matches("a=t,").count(),
                if step == 0 { 6 } else { 0 }
            );
            assert_eq!(painter.visible_images(), if covered { 0 } else { 6 });
            term.vt_write(&bytes);
            assert_eq!(text(&term).trim(), if covered { "P" } else { "" });
            let snapshot = state.update(&term).unwrap();
            let mut visible = images.update(&snapshot).unwrap();
            let mut ids = Vec::new();
            while let Some(item) = visible.next() {
                let placement = item.unwrap();
                ids.push(placement.image_id);
                assert_eq!(placement.viewport_col, placement.image_id as i32);
            }
            ids.sort_unstable();
            assert_eq!(ids, if covered { vec![] } else { (1..=6).collect() });
            for id in 1..=6 {
                let uploaded = term.kitty_graphics().unwrap().image(id).unwrap();
                assert_eq!(uploaded.data().unwrap(), &[id as u8, 0, 0, 255]);
            }
            assert!(painter.paint(&picture, size).unwrap().is_empty());
        }
        picture.covered.clear();
        term.vt_write(&painter.paint(&picture, Size::new(12, 8)).unwrap());
        for id in 1..=6 {
            assert!(term.kitty_graphics().unwrap().image(id).is_none());
        }
    }

    #[test]
    fn each_terminal_catches_up_from_whatever_it_shows() {
        let mut screen = Screen::new();
        let pictures = screen.pictures();
        screen.attach(1, view(12, 3));
        let mut draw = |lines: &'static str, cursor: Option<(u16, u16)>| {
            screen.draw(|frame| {
                frame.render_widget(ratatui::text::Text::from(lines), frame.area());
                if let Some(cursor) = cursor {
                    frame.set_cursor_position(cursor);
                }
                Extras::default()
            });
            pictures.borrow().clone()
        };
        let mut same = (Painter::default(), emulator(12, 3));
        let mut small = (Painter::default(), emulator(7, 2));
        let mut large = (Painter::default(), emulator(20, 5));

        let first = draw("hello world\nsecond\nthird", Some((4, 1)));
        let bytes = same.0.paint(&first, Size::new(12, 3)).unwrap();
        same.1.vt_write(&bytes);
        assert_eq!(text(&same.1), "hello world\nsecond\nthird");
        assert!(same.0.paint(&first, Size::new(12, 3)).unwrap().is_empty());

        let last = draw("hello 世界x\nsecond", None);
        for (client, size) in [
            (&mut same, Size::new(12, 3)),
            (&mut small, Size::new(7, 2)),
            (&mut large, Size::new(20, 5)),
        ] {
            let bytes = client.0.paint(&last, size).unwrap();
            client.1.vt_write(&bytes);
        }
        assert_eq!(text(&same.1), "hello 世界x\nsecond");
        assert_eq!(text(&large.1), "hello 世界x\nsecond");
        assert_eq!(text(&small.1), "hello\nsecond");
    }
}
