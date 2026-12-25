use crate::decoration::{Decorated, Decoration};
use crossterm::cursor::SetCursorStyle;
use ghostty_vt::{
    RenderState, Terminal,
    error::{Error, Result},
    render::{CellIterator, CursorVisualStyle, RowIterator, Snapshot},
    screen::{CellContentTag, CellWide},
    style::{Palette, PaletteIndex, RgbColor, StyleColor, Underline},
    terminal::{Mode, Point, PointCoordinate},
};
use naive_client::TerminalSpec;
use ratatui::{
    Frame,
    buffer::{Buffer, Cell},
    layout::{Position, Rect, Size},
    style::{Color, Modifier, Stylize},
    text::Line,
};
use std::sync::Arc;
use unicode_width::UnicodeWidthStr;

fn rgb(value: RgbColor) -> Color {
    Color::Rgb(value.r, value.g, value.b)
}

/// Return None until the program chooses a shape.
fn cursor_shape(snapshot: &Snapshot) -> Result<Option<SetCursorStyle>> {
    use SetCursorStyle::*;
    let blinking = snapshot.cursor_blinking()?;
    Ok(Some(match (snapshot.cursor_visual_style()?, blinking) {
        (CursorVisualStyle::Block, true) => BlinkingBlock,
        (CursorVisualStyle::Block, false) => SteadyBlock,
        (CursorVisualStyle::Underline, true) => BlinkingUnderScore,
        (CursorVisualStyle::Underline, false) => SteadyUnderScore,
        (CursorVisualStyle::Bar, true) => BlinkingBar,
        (CursorVisualStyle::Bar, false) => SteadyBar,
        // The default set by `emulator` in the parent module.
        _ => return Ok(None),
    }))
}

/// Programs can redefine colors for themselves. Everything they leave alone
/// keeps the palette of the outer terminal and the pane's own defaults.
struct Colors {
    fg: Color,
    bg: Color,
    palette: Palette,
    defaults: Palette,
}

impl Colors {
    fn new(term: &Terminal) -> Result<Self> {
        let mut fg = term.fg_color()?;
        let mut bg = term.bg_color()?;
        if term.mode(Mode::REVERSE_COLORS)? && fg.is_some() && bg.is_some() {
            std::mem::swap(&mut fg, &mut bg);
        }
        Ok(Self {
            fg: fg.map_or(Color::Reset, rgb),
            bg: bg.map_or(Color::Reset, rgb),
            palette: term.color_palette()?,
            defaults: term.default_color_palette()?,
        })
    }

    fn indexed(&self, index: PaletteIndex) -> Color {
        let color = self.palette.get(index);
        if color == self.defaults.get(index) {
            Color::Indexed(index.0)
        } else {
            rgb(color)
        }
    }

    fn resolve(&self, value: StyleColor, default: Color) -> Color {
        match value {
            StyleColor::None => default,
            StyleColor::Palette(index) => self.indexed(index),
            StyleColor::Rgb(color) => rgb(color),
        }
    }
}

/// Everything a pane shows, detached from the emulator.
pub(super) struct Shot {
    buffer: Buffer,
    images: Vec<(Arc<naive_ui::Graphic>, crate::graphics::Embedded)>,
    decorations: Vec<Decorated>,
    cursor: Option<(Position, Option<SetCursorStyle>)>,
    /// Rows that continue the previous one, and the spaces between them.
    joins: Vec<(u16, usize)>,
}

impl Shot {
    pub fn fits(&self, columns: u16, rows: u16) -> bool {
        self.buffer.area.as_size() == Size::new(columns, rows)
    }

    pub fn lines(&self, area: Rect) -> Vec<crate::selection::TextLine> {
        let joins = self.joins.iter().filter(|(y, _)| *y < area.height);
        joins
            .map(|&(y, join)| crate::selection::TextLine {
                area: Rect::new(area.x, area.y + y, area.width, 1),
                join: Some(" ".repeat(join)),
                tabs: Vec::new(),
                cell: None,
            })
            .collect()
    }

    /// The images of the program that reach into `area`.
    pub fn images(&self, area: Rect) -> Vec<crate::graphics::Strip> {
        let pane = area.intersection(Rect::from((area.as_position(), self.buffer.area.as_size())));
        let images = self.images.iter();
        images
            .filter_map(|(image, placed)| {
                crate::graphics::Strip::embedded(image.clone(), pane, *placed)
            })
            .collect()
    }

    /// Return the shape the program chose for the cursor placed here, if any.
    pub fn draw(
        &self,
        frame: &mut Frame,
        area: Rect,
        cursor: bool,
        decorations: &mut Vec<Decorated>,
    ) -> Option<SetCursorStyle> {
        let inside = |at: Position| at.x < area.width && at.y < area.height;
        let moved = |at: Position| Position::new(area.x + at.x, area.y + at.y);
        let buffer = frame.buffer_mut();
        for at in self.buffer.area.positions().filter(|at| inside(*at)) {
            let cell = &self.buffer[at];
            buffer[moved(at)] = cell.clone();
            // Half of a wide character would spill into the next pane.
            if at.x + 1 == area.width && cell.symbol().width() > 1 {
                buffer[moved(at)].set_symbol(" ");
            }
        }
        let visible = self.decorations.iter().filter(|cell| inside(cell.at));
        decorations.extend(visible.map(|cell| Decorated {
            at: moved(cell.at),
            ..cell.clone()
        }));
        let (at, shape) = self.cursor.filter(|(at, _)| cursor && inside(*at))?;
        frame.set_cursor_position(moved(at));
        shape
    }
}

pub(super) struct Renderer {
    state: RenderState,
    rows: RowIterator,
    cells: CellIterator,
    images: super::images::Images,
    symbol: String,
}

impl Renderer {
    pub fn new() -> Result<Self> {
        Ok(Self {
            state: RenderState::new()?,
            rows: RowIterator::new()?,
            cells: CellIterator::new()?,
            images: super::images::Images::new()?,
            symbol: String::new(),
        })
    }

    /// Let a change to an image travel as a part drawn over it.
    pub fn set_image_parts(&mut self, allowed: bool) {
        self.images.parts = allowed;
    }

    pub fn capture(&mut self, term: &Terminal) -> Result<Shot> {
        let area = Rect::new(0, 0, term.cols()?, term.rows()?);
        let colors = Colors::new(term)?;
        let mut blank = Cell::default();
        blank.set_fg(colors.fg).set_bg(colors.bg);
        let mut buffer = Buffer::filled(area, blank);
        let mut decorations = Vec::new();
        let mut joins = Vec::new();
        // A wide character that did not fit leaves a cell that is not a space.
        let mut spacer = false;
        let mut last_link: Option<Arc<str>> = None;
        // Ratatui starts with an empty back buffer even when Ghostty has no
        // dirty rows (for example, when returning to a hidden editor).
        let snapshot = self.state.update(term)?;
        let mut rows = self.rows.update(&snapshot)?;
        for y in 0..area.height {
            let Some(row) = rows.next() else { break };
            if y > 0 && row.raw_row()?.is_wrap_continuation()? {
                let end = area.width - u16::from(spacer);
                let blank = |x: &u16| {
                    let wide = *x > 0 && buffer[(*x - 1, y - 1)].symbol().width() > 1;
                    buffer[(*x, y - 1)].symbol() == " " && !wide
                };
                joins.push((y, (0..end).rev().take_while(blank).count()));
            }
            let mut cells = self.cells.update(row)?;
            for x in 0..area.width {
                let Some(cell) = cells.next() else { break };
                let raw = cell.raw_cell()?;
                spacer = raw.wide()? == CellWide::SpacerHead;
                let target = &mut buffer[(x, y)];
                // An erased cell can carry a background without a style.
                match raw.content_tag()? {
                    CellContentTag::BgColorPalette => {
                        target.bg = colors.indexed(raw.bg_color_palette()?);
                        continue;
                    }
                    CellContentTag::BgColorRgb => {
                        target.bg = rgb(raw.bg_color_rgb()?);
                        continue;
                    }
                    _ => {}
                }
                if raw.has_text()? {
                    if matches!(raw.wide()?, CellWide::SpacerHead | CellWide::SpacerTail) {
                        continue;
                    }
                    self.symbol.clear();
                    cell.graphemes_utf8(&mut self.symbol)?;
                    // This character only reserves a cell for part of an image.
                    if self.symbol.starts_with('\u{10EEEE}') {
                        continue;
                    }
                    target.set_symbol(&self.symbol);
                }
                let mut decoration = Decoration::default();
                if cell.has_styling()? {
                    let style = cell.style()?;
                    target.fg = colors.resolve(style.fg_color, colors.fg);
                    target.bg = colors.resolve(style.bg_color, colors.bg);
                    target.underline_color = colors.resolve(style.underline_color, Color::Reset);
                    target.modifier.set(Modifier::BOLD, style.bold);
                    target.modifier.set(Modifier::DIM, style.faint);
                    target.modifier.set(Modifier::ITALIC, style.italic);
                    target
                        .modifier
                        .set(Modifier::UNDERLINED, style.underline != Underline::None);
                    target.modifier.set(Modifier::REVERSED, style.inverse);
                    target.modifier.set(Modifier::HIDDEN, style.invisible);
                    target
                        .modifier
                        .set(Modifier::CROSSED_OUT, style.strikethrough);
                    target.modifier.set(Modifier::SLOW_BLINK, style.blink);
                    decoration.underline = match style.underline {
                        Underline::Double => 2,
                        Underline::Curly => 3,
                        Underline::Dotted => 4,
                        Underline::Dashed => 5,
                        _ => 0,
                    };
                }
                if raw.has_hyperlink()? {
                    let link = hyperlink(term, x, y)?;
                    if last_link.as_deref() != link.as_deref() {
                        last_link = link.map(Into::into);
                    }
                    decoration.link.clone_from(&last_link);
                }
                if decoration != Decoration::default() {
                    decorations.push(Decorated {
                        at: Position::new(x, y),
                        symbol: target.symbol().into(),
                        decoration,
                    });
                }
            }
        }
        let mut cursor = None;
        if term.is_viewport_active()?
            && snapshot.cursor_visible()?
            && let Some(at) = snapshot.cursor_viewport()?
        {
            cursor = Some((Position::new(at.x, at.y), cursor_shape(&snapshot)?));
        }
        let images = self.images.visible(term, &snapshot)?;
        snapshot.clean()?;
        Ok(Shot {
            buffer,
            images,
            decorations,
            cursor,
            joins,
        })
    }
}

fn hyperlink(term: &Terminal, x: u16, y: u16) -> Result<Option<String>> {
    let cell = term.grid_ref(Point::Viewport(PointCoordinate { x, y: y.into() }))?;
    // Longer addresses are data rather than something to click.
    let mut bytes = [0; 2048];
    let len = match cell.hyperlink_uri(&mut bytes) {
        Err(Error::OutOfSpace { .. }) => return Ok(None),
        len => len?,
    };
    // This text ends up inside a control sequence of the outer terminal.
    let link = std::str::from_utf8(&bytes[..len]).ok();
    Ok(link
        .filter(|link| !link.is_empty() && !link.contains(char::is_control))
        .map(Into::into))
}

pub(super) fn bar(
    frame: &mut Frame,
    area: Rect,
    spec: &TerminalSpec,
    warning: Option<&str>,
    palette: &crate::palette::Palette,
) {
    if area.is_empty() {
        return;
    }
    let height = area.height - 1;
    let bar = Rect::new(area.x, area.y + height, area.width, 1);
    if let Some(text) = warning {
        let line = Line::from(text.replace(char::is_control, " "))
            .fg(palette.fg("text"))
            .bg(palette.bg("panel"));
        frame.render_widget(line, bar);
        return;
    }
    let program = spec.argv.first().map_or("shell", String::as_str);
    let detail = format!("{}   {}", program, spec.cwd.display()).replace(char::is_control, " ");
    let line = Line::from(vec![
        " F12  Naive ".fg(palette.fg("terminal")).bold(),
        "  Ctrl-\\ Ctrl-n   ".fg(palette.fg("special")),
        detail.fg(palette.fg("text")),
    ])
    .bg(palette.bg("panel"));
    frame.render_widget(line, bar);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    fn draw(
        renderer: &mut Renderer,
        frame: &mut Frame,
        area: Rect,
        term: &Terminal,
        cursor: bool,
    ) -> Vec<Decorated> {
        let mut decorations = Vec::new();
        let shot = renderer.capture(term).unwrap();
        shot.draw(frame, area, cursor, &mut decorations);
        decorations
    }

    #[test]
    fn split_clips_output_and_only_moves_the_cursor_when_captured() {
        let mut term = Terminal::new(Default::default()).unwrap();
        let mut renderer = Renderer::new().unwrap();
        let mut tui = ratatui::Terminal::new(TestBackend::new(32, 10)).unwrap();
        let area = Rect::new(9, 3, 12, 4);
        term.vt_write(b"first line overflows\r\nedit");
        for capture in [true, false] {
            tui.draw(|frame| {
                frame.set_cursor_position((1, 1));
                draw(&mut renderer, frame, area, &term, capture);
            })
            .unwrap();
            let buf = tui.backend().buffer();
            assert_eq!(buf[(9, 3)].symbol(), "f");
            assert_eq!(buf[(9, 4)].symbol(), "e");
            assert_eq!(buf[(21, 3)].symbol(), " ");
            assert_eq!(buf[(8, 3)].symbol(), " ");
            tui.backend_mut()
                .assert_cursor_position(if capture { (13, 4) } else { (1, 1) });
        }
    }

    #[test]
    fn paints_graphemes_color_and_erase_background_on_repeated_draws() {
        let mut term = Terminal::new(Default::default()).unwrap();
        let mut renderer = Renderer::new().unwrap();
        let mut tui = ratatui::Terminal::new(TestBackend::new(80, 25)).unwrap();
        term.vt_write(b"\x1b[1;3;4;9;38;5;135;48;2;1;2;3m");
        for chunk in "界e\u{301}!".as_bytes().chunks(2) {
            term.vt_write(chunk);
        }
        term.vt_write(b"\x1b[0;42m\x1b[K");
        for _ in 0..2 {
            tui.draw(|frame| {
                draw(&mut renderer, frame, frame.area(), &term, true);
            })
            .unwrap();
            let buf = tui.backend().buffer();
            assert_eq!(buf[(0, 0)].symbol(), "界");
            let c = &buf[(2, 0)];
            assert_eq!(c.symbol(), "e\u{301}");
            assert_eq!(c.fg, Color::Indexed(135));
            assert_eq!(c.bg, Color::Rgb(1, 2, 3));
            assert!(c.modifier.contains(
                Modifier::BOLD | Modifier::ITALIC | Modifier::UNDERLINED | Modifier::CROSSED_OUT
            ));
            assert_eq!(buf[(3, 0)].symbol(), "!");
            assert_eq!(buf[(4, 0)].bg, Color::Indexed(2));
            tui.backend_mut().assert_cursor_position((4, 0));
        }
    }

    #[test]
    fn redefined_colors_and_reverse_video_apply_to_the_pane() {
        let mut term = Terminal::new(Default::default()).unwrap();
        let mut renderer = Renderer::new().unwrap();
        let [white, black] = [255, 0].map(|v| RgbColor { r: v, g: v, b: v });
        term.set_default_fg_color(Some(white)).unwrap();
        term.set_default_bg_color(Some(black)).unwrap();
        let mut cell = |bytes: &str, x| {
            term.vt_write(bytes.as_bytes());
            renderer.capture(&term).unwrap().buffer[(x, 0)].clone()
        };
        // Bold text keeps the background of the empty cells around it.
        assert_eq!(cell("\x1b[1;31mX", 0).bg, rgb(black));
        assert_eq!(cell("", 0).fg, Color::Indexed(1));
        assert_eq!(cell("", 5).bg, rgb(black));
        assert_eq!(cell("\x1b[?5h", 5).bg, rgb(white));
        assert_eq!(cell("\x1b[?5l", 5).bg, rgb(black));
        let blue = Color::Rgb(0, 0, 255);
        assert_eq!(cell("\x1b]4;1;rgb:00/00/ff\x07", 0).fg, blue);
        assert_eq!(cell("\x1b]11;rgb:00/00/ff\x07", 5).bg, blue);
    }

    #[test]
    fn resize_and_screen_switch_restore_content_without_overwriting_bar() {
        let mut term = Terminal::new(Default::default()).unwrap();
        let mut renderer = Renderer::new().unwrap();
        let mut tui = ratatui::Terminal::new(TestBackend::new(12, 4)).unwrap();
        term.vt_write(b"shell");
        term.resize(12, 3, 0, 0).unwrap();
        for (sequence, expected) in [("\x1b[?1049h\x1b[Heditor", "e"), ("\x1b[?1049l", "s")] {
            term.vt_write(sequence.as_bytes());
            tui.draw(|frame| {
                draw(&mut renderer, frame, frame.area(), &term, true);
            })
            .unwrap();
            let buf = tui.backend().buffer();
            assert_eq!(buf[(0, 0)].symbol(), expected);
            assert_eq!(buf[(0, 3)].symbol(), " ");
        }
    }
}
