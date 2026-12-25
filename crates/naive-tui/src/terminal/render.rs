use crate::palette::Palette;
use crossterm::cursor::SetCursorStyle;
use ghostty_vt::{
    RenderState, Terminal,
    error::Result,
    render::{CellIterator, CursorVisualStyle, RowIterator, Snapshot},
    screen::{CellContentTag, CellWide},
    style::{StyleColor, Underline},
};
use naive_client::TerminalSpec;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Stylize},
    text::Line,
};

fn color(value: StyleColor) -> Color {
    match value {
        StyleColor::None => Color::Reset,
        StyleColor::Palette(index) => Color::Indexed(index.0),
        StyleColor::Rgb(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
    }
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

pub(super) struct Renderer {
    state: RenderState,
    rows: RowIterator,
    cells: CellIterator,
    symbol: String,
}

impl Renderer {
    pub fn new() -> Result<Self> {
        Ok(Self {
            state: RenderState::new()?,
            rows: RowIterator::new()?,
            cells: CellIterator::new()?,
            symbol: String::new(),
        })
    }

    /// Return the shape the program chose for the cursor placed here, if any.
    pub fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        term: &Terminal,
        cursor: bool,
    ) -> Result<Option<SetCursorStyle>> {
        let height = area.height.min(term.rows()?);
        if height == 0 || area.width == 0 {
            return Ok(None);
        }
        // Ratatui starts with an empty back buffer even when Ghostty has no
        // dirty rows (for example, when returning to a hidden editor).
        let snapshot = self.state.update(term)?;
        let mut rows = self.rows.update(&snapshot)?;
        let buffer = frame.buffer_mut();
        for y in 0..height {
            let Some(row) = rows.next() else { break };
            let mut cells = self.cells.update(row)?;
            for x in 0..area.width {
                let Some(cell) = cells.next() else { break };
                let raw = cell.raw_cell()?;
                let target = &mut buffer[(area.x + x, area.y + y)];
                // An erased cell can carry a background without a style.
                match raw.content_tag()? {
                    CellContentTag::BgColorPalette => {
                        target.bg = Color::Indexed(raw.bg_color_palette()?.0);
                        continue;
                    }
                    CellContentTag::BgColorRgb => {
                        let rgb = raw.bg_color_rgb()?;
                        target.bg = Color::Rgb(rgb.r, rgb.g, rgb.b);
                        continue;
                    }
                    _ => {}
                }
                if raw.has_text()? {
                    match raw.wide()? {
                        CellWide::SpacerHead | CellWide::SpacerTail => continue,
                        CellWide::Wide if x + 1 == area.width => continue,
                        _ => {}
                    }
                    self.symbol.clear();
                    cell.graphemes_utf8(&mut self.symbol)?;
                    target.set_symbol(&self.symbol);
                }
                if cell.has_styling()? {
                    let style = cell.style()?;
                    target.fg = color(style.fg_color);
                    target.bg = color(style.bg_color);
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
                }
            }
        }
        let mut shape = None;
        if cursor
            && term.is_viewport_active()?
            && snapshot.cursor_visible()?
            && let Some(cursor) = snapshot.cursor_viewport()?
            && cursor.y < height
            && cursor.x < area.width
        {
            frame.set_cursor_position((area.x + cursor.x, area.y + cursor.y));
            shape = cursor_shape(&snapshot)?;
        }
        snapshot.clean()?;
        Ok(shape)
    }
}

pub(super) fn bar(
    frame: &mut Frame,
    area: Rect,
    spec: &TerminalSpec,
    warning: Option<&str>,
    palette: &Palette,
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
                renderer.draw(frame, area, &term, capture).unwrap();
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
                renderer.draw(frame, frame.area(), &term, true).unwrap();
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
    fn resize_and_screen_switch_restore_content_without_overwriting_bar() {
        let mut term = Terminal::new(Default::default()).unwrap();
        let mut renderer = Renderer::new().unwrap();
        let mut tui = ratatui::Terminal::new(TestBackend::new(12, 4)).unwrap();
        term.vt_write(b"shell");
        term.resize(12, 3, 0, 0).unwrap();
        for (sequence, expected) in [("\x1b[?1049h\x1b[Heditor", "e"), ("\x1b[?1049l", "s")] {
            term.vt_write(sequence.as_bytes());
            tui.draw(|frame| {
                renderer.draw(frame, frame.area(), &term, true).unwrap();
            })
            .unwrap();
            let buf = tui.backend().buffer();
            assert_eq!(buf[(0, 0)].symbol(), expected);
            assert_eq!(buf[(0, 3)].symbol(), " ");
        }
    }
}
