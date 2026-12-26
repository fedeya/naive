//! One PTY and emulator per live command. Only the outer TUI writes to stdout.
mod images;
mod input;
mod render;
mod title;

use std::{
    cell::RefCell,
    env,
    io::{self, Read, Write},
    rc::Rc,
    sync::mpsc as sync,
    thread,
    time::{Duration, Instant},
};

use crossterm::{cursor::SetCursorStyle, event::Event};
use ghostty_vt::{
    Event as VtEvent, Terminal as Emulator, TerminalOptions, focus,
    style::RgbColor,
    terminal::{ClipboardWritePolicy, ColorScheme, CursorStyle, Mode, ScrollViewport},
};
use naive_client::{TerminalAlert, TerminalScroll, TerminalSpec};
use portable_pty::{Child, CommandBuilder, PtySize, native_pty_system};
use ratatui::{
    Frame,
    layout::{Rect, Size},
    style::Color,
};
use tokio::sync::mpsc;

use crate::decoration::Decorated;

pub struct TerminalOutput {
    pub(super) id: u64,
    // An empty chunk ends the stream, after all previous output.
    pub(super) bytes: Vec<u8>,
}

// Long enough for any real frame. Ghostty waits this long too.
const HOLD: Duration = Duration::from_secs(1);
const BELL: Duration = Duration::from_millis(250);
// An animation asks for its next frame no sooner than this.
const FRAME: Duration = Duration::from_millis(16);
// Protects the workspace from a program that floods it with notifications.
const ALERTS: usize = 8;

/// Synchronized output. A program that starts a frame wants the previous one
/// to stay on screen until the new one is complete.
struct Hold {
    renderer: render::Renderer,
    visible: bool,
    shot: Option<(Instant, render::Shot)>,
    cached: Option<render::Shot>,
    dirty: bool,
}

/// What a frame needs to know about a terminal after drawing it.
#[derive(Default)]
pub(super) struct Drawn {
    /// The shape the program chose for the cursor placed here, if any.
    pub cursor_shape: Option<SetCursorStyle>,
    pub decorations: Vec<Decorated>,
    pub graphics: Vec<crate::graphics::Strip>,
    pub lines: Vec<crate::selection::TextLine>,
    /// Draw again after this time even without new output.
    pub redraw: Option<Duration>,
}

pub(super) struct Terminal {
    /// Present until the terminal closes.
    child: Option<Box<dyn Child + Send + Sync>>,
    foreground: Rc<title::Foreground>,
    emulator: Emulator,
    hold: Rc<RefCell<Hold>>,
    input: input::Input,
    writer: sync::SyncSender<Vec<u8>>,
    size: PtySize,
    /// Pixels per cell of the outer terminal, once one that draws images is known.
    cell: Option<(u16, u16)>,
    warning: Option<String>,
    focused: bool,
    default_colors: Option<(Option<RgbColor>, Option<RgbColor>)>,
    scheme: Option<ColorScheme>,
    alerts: Vec<TerminalAlert>,
    last_bell: Option<Instant>,
    /// Animated images measure their frames from here.
    started: Instant,
}

#[cfg(test)]
fn size(area: Size) -> PtySize {
    content_size(area, false, None)
}

/// Programs size their images from the pixels, so those follow the cells.
fn content_size(area: Size, bar: bool, cell: Option<(u16, u16)>) -> PtySize {
    let rows = area.height.saturating_sub(u16::from(bar)).max(1);
    let cols = area.width.max(1);
    let (width, height) = cell.unwrap_or_default();
    PtySize {
        rows,
        cols,
        pixel_width: cols.saturating_mul(width),
        pixel_height: rows.saturating_mul(height),
    }
}

fn cell(size: PtySize) -> (u32, u32) {
    let cell = |pixels: u16, cells: u16| u32::from(pixels / cells.max(1));
    (
        cell(size.pixel_width, size.cols),
        cell(size.pixel_height, size.rows),
    )
}

fn emulator(size: PtySize) -> ghostty_vt::error::Result<Emulator> {
    let mut term = Emulator::new(TerminalOptions {
        cols: size.cols,
        rows: size.rows,
        ..Default::default()
    })?;
    term.set_scrollback_max_lines(Some(2000))?;
    // Never let the embedded program access the host clipboard via VT, or
    // files other than the images it hands over in a temporary one. It can
    // draw images once an outer terminal that shows them is known.
    term.set_kitty_image_storage_limit(0)?
        .set_kitty_image_from_file_allowed(false)?
        .set_kitty_image_temp_file_dir(None)?
        .set_kitty_image_from_shared_mem_allowed(false)?;
    term.set_clipboard_write_policy(ClipboardWritePolicy::Deny);
    term.set_size_reports(false);
    // Programs cannot request a hollow block, so it marks a cursor whose shape
    // is still up to the outer terminal.
    term.set_default_cursor_style(Some(CursorStyle::BlockHollow))?;
    let (width, height) = cell(size);
    if width > 0 && height > 0 {
        term.resize(size.cols, size.rows, width, height)?;
        images::enable(&mut term)?;
    }
    Ok(term)
}

impl Terminal {
    pub fn spawn(
        spec: &TerminalSpec,
        area: Size,
        output: mpsc::Sender<TerminalOutput>,
        id: u64,
        control: Option<&std::path::Path>,
        cell: Option<(u16, u16)>,
    ) -> io::Result<Self> {
        let size = content_size(area, false, cell);
        let mut emulator = emulator(size).map_err(io::Error::other)?;
        let hold = hold(&mut emulator).map_err(io::Error::other)?;
        let input = input::Input::new().map_err(io::Error::other)?;
        let pair = native_pty_system()
            .openpty(size)
            .map_err(io::Error::other)?;
        let mut cmd = if let Some((program, args)) = spec.argv.split_first() {
            let mut cmd = CommandBuilder::new(program);
            cmd.args(args);
            cmd
        } else {
            let mut cmd =
                CommandBuilder::new(env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into()));
            cmd.arg("-i");
            cmd
        };
        cmd.cwd(&spec.cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("PWD", &spec.cwd);
        for key in [
            "LINES",
            "COLUMNS",
            "TERM_PROGRAM",
            "NAIVE_GRAPHICS",
            "KITTY_WINDOW_ID",
            "KITTY_LISTEN_ON",
            "TMUX",
            "TMUX_PANE",
        ] {
            cmd.env_remove(key);
        }
        if let Some(path) = control {
            cmd.env("NAIVE_SOCKET", path);
            cmd.env("NAIVE_TERMINAL_ID", id.to_string());
            cmd.env("NAIVE_BIN", env::current_exe()?);
        } else {
            for key in ["NAIVE_SOCKET", "NAIVE_TERMINAL_ID", "NAIVE_BIN"] {
                cmd.env_remove(key);
            }
        }
        let mut reader = pair.master.try_clone_reader().map_err(io::Error::other)?;
        let mut writer = pair.master.take_writer().map_err(io::Error::other)?;
        let program = cmd
            .get_argv()
            .first()
            .and_then(|path| std::path::Path::new(path).file_name())
            .map(|name| name.to_string_lossy().into_owned());
        let child = pair.slave.spawn_command(cmd).map_err(io::Error::other)?;
        let launched = child
            .process_id()
            .zip(program)
            .map(|(pid, name)| (pid as i32, name));
        drop(pair.slave);

        // Neither a long paste nor a busy background command should block the UI.
        let (tx, rx) = sync::sync_channel::<Vec<u8>>(256);
        let terminal = Self {
            child: Some(child),
            foreground: Rc::new(title::Foreground::new(pair.master, launched)),
            emulator,
            hold,
            input,
            writer: tx,
            size,
            cell,
            warning: None,
            focused: false,
            default_colors: None,
            scheme: None,
            alerts: Vec::new(),
            last_bell: None,
            started: Instant::now(),
        };
        thread::Builder::new()
            .name("naive-pty-input".into())
            .spawn(move || {
                for bytes in rx {
                    if writer
                        .write_all(&bytes)
                        .and_then(|_| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
        thread::Builder::new()
            .name("naive-pty-output".into())
            .spawn(move || {
                let mut buffer = [0; 8192];
                loop {
                    let len = match reader.read(&mut buffer) {
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => 0, // A closed slave commonly reports EIO.
                        Ok(len) => len,
                    };
                    let chunk = TerminalOutput {
                        id,
                        bytes: buffer[..len].to_vec(),
                    };
                    if output.blocking_send(chunk).is_err() || len == 0 {
                        break;
                    }
                }
            })?;
        Ok(terminal)
    }

    pub fn process(&mut self, bytes: &[u8], visible: bool) {
        {
            let mut hold = self.hold.borrow_mut();
            hold.visible = visible;
            hold.dirty = true;
        }
        self.emulator.vt_write(bytes);
        self.flush_replies();
    }

    /// Follow the cells of the outer terminal that sets the layout. One that
    /// draws no images leaves the pixels as they were. Outer terminals that
    /// share those cells can receive only the part of an image that changed.
    pub fn set_cell(&mut self, cell: Option<(u16, u16)>, shared: bool) {
        let changed = self.cell != cell.or(self.cell);
        self.cell = cell.or(self.cell);
        let mut hold = self.hold.borrow_mut();
        hold.renderer.set_image_parts(shared);
        if changed {
            hold.dirty = true;
        }
    }

    /// Bells and notifications since the last call.
    pub fn take_alerts(&mut self) -> Vec<TerminalAlert> {
        std::mem::take(&mut self.alerts)
    }

    /// Whether clicks and drags belong to the program.
    pub fn tracks_mouse(&self) -> bool {
        matches!(self.emulator.is_mouse_tracking(), Ok(true))
    }

    pub fn focused(&self) -> bool {
        self.focused
    }

    /// Tell the program whether it has the keyboard, if it asked to know.
    pub fn focus(&mut self, focused: bool) {
        if self.focused == focused {
            return;
        }
        self.focused = focused;
        let event = if focused {
            focus::Event::Gained
        } else {
            focus::Event::Lost
        };
        self.report(Mode::FOCUS_EVENT, |bytes| event.encode(bytes));
    }

    /// Send a report that nobody waits for, so it can be dropped.
    fn report(
        &self,
        mode: Mode,
        encode: impl FnOnce(&mut [u8]) -> ghostty_vt::error::Result<usize>,
    ) {
        let mut bytes = [0; 16];
        if matches!(self.emulator.mode(mode), Ok(true))
            && let Ok(len) = encode(&mut bytes)
        {
            let _ = self.writer.try_send(bytes[..len].to_vec());
        }
    }

    pub fn scroll(&mut self, scroll: TerminalScroll) {
        self.emulator.scroll_viewport(match scroll {
            TerminalScroll::Rows(rows) => ScrollViewport::Delta(rows as isize),
            TerminalScroll::Top => ScrollViewport::Top,
            TerminalScroll::Bottom => ScrollViewport::Bottom,
        });
        self.hold.borrow_mut().dirty = true;
    }

    /// Programs that ask for colors should see those of the pane they are in.
    fn adopt(&mut self, palette: &crate::palette::Palette) -> ghostty_vt::error::Result<()> {
        let color = |color| match color {
            Color::Rgb(r, g, b) => Some(RgbColor { r, g, b }),
            _ => None,
        };
        let fg = color(palette.fg("text"));
        let bg = color(palette.bg("base"));
        if self.default_colors == Some((fg, bg)) {
            return Ok(());
        }
        self.default_colors = Some((fg, bg));
        self.hold.borrow_mut().dirty = true;
        self.emulator
            .set_default_fg_color(fg)?
            .set_default_bg_color(bg)?;
        let scheme = bg.map(|RgbColor { r, g, b }| {
            let light = 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b);
            if light > 127_500 {
                ColorScheme::Light
            } else {
                ColorScheme::Dark
            }
        });
        if self.scheme != scheme {
            self.scheme = scheme;
            self.emulator.set_color_scheme(scheme);
            if let Some(scheme) = scheme {
                self.report(Mode::COLOR_SCHEME_REPORT, |bytes| {
                    scheme.encode_report(bytes)
                });
            }
        }
        Ok(())
    }

    fn flush_replies(&mut self) {
        // Drain even when hidden. Only replies to the child may leave the
        // emulator as bytes. Alerts reach plugins as plain data.
        let (bytes, alerts) = drain(&mut self.emulator);
        for alert in alerts {
            if alert == TerminalAlert::Bell {
                if self.last_bell.is_some_and(|at| at.elapsed() < BELL) {
                    continue;
                }
                self.last_bell = Some(Instant::now());
            }
            if self.alerts.len() < ALERTS {
                self.alerts.push(alert);
            }
        }
        if !bytes.is_empty() && self.writer.try_send(bytes).is_err() {
            self.warning = Some("Terminal busy · reply not sent".into());
        }
    }

    fn resize(&mut self, size: PtySize) -> io::Result<()> {
        if self.size == size {
            return Ok(());
        }
        self.foreground
            .master
            .resize(size)
            .map_err(io::Error::other)?;
        let (width, height) = cell(size);
        self.emulator
            .resize(size.cols, size.rows, width, height)
            .map_err(io::Error::other)?;
        if width > 0 && height > 0 {
            images::enable(&mut self.emulator).map_err(io::Error::other)?;
        }
        self.size = size;
        self.hold.borrow_mut().dirty = true;
        self.flush_replies();
        Ok(())
    }

    pub fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        cursor: bool,
        palette: &crate::palette::Palette,
    ) -> Drawn {
        let bar = self.warning.is_some();
        if let Err(e) = self.resize(content_size(area.as_size(), bar, self.cell)) {
            self.warning = Some(format!("Resize failed · {e}"));
        }
        let mut drawn = Drawn::default();
        if let Err(e) = self
            .adopt(palette)
            .and_then(|()| self.show(frame, area, cursor, &mut drawn))
        {
            self.warning = Some(format!("Render failed · {e}"));
        }
        if let Some(warning) = &self.warning {
            render::bar(frame, area, warning, palette);
        }
        drawn
    }

    fn show(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        cursor: bool,
        drawn: &mut Drawn,
    ) -> ghostty_vt::error::Result<()> {
        // Without stored images there is nothing to play.
        let now = self.started.elapsed();
        let animated = match self.emulator.tick_kitty_animations(now.as_millis() as u64) {
            Ok(Some(due)) => {
                drawn.redraw = Some(Duration::from_millis(due).saturating_sub(now).max(FRAME));
                true
            }
            _ => false,
        };
        let mut hold = self.hold.borrow_mut();
        if animated {
            hold.dirty = true;
        }
        if let Some((since, _)) = &hold.shot
            && since.elapsed() >= HOLD
        {
            hold.shot = None;
            hold.dirty = true;
            // The callback borrows the same state.
            drop(hold);
            self.emulator.set_mode(Mode::SYNC_OUTPUT, false)?;
            hold = self.hold.borrow_mut();
        }
        let held = hold
            .shot
            .as_ref()
            .filter(|(_, shot)| shot.fits(self.size.cols, self.size.rows))
            .map(|(since, _)| *since);
        let shot = if let Some(since) = held {
            let remaining = HOLD.saturating_sub(since.elapsed());
            drawn.redraw = Some(drawn.redraw.map_or(remaining, |frame| frame.min(remaining)));
            &hold.shot.as_ref().unwrap().1
        } else {
            let needs_capture = hold.dirty
                || hold
                    .cached
                    .as_ref()
                    .is_none_or(|shot| !shot.fits(self.size.cols, self.size.rows));
            if needs_capture {
                let fresh = hold.renderer.capture(&self.emulator)?;
                hold.cached = Some(fresh);
                hold.dirty = false;
            }
            hold.cached.as_ref().unwrap()
        };
        drawn.cursor_shape = shot.draw(frame, area, cursor, &mut drawn.decorations);
        drawn.graphics = shot.images(area);
        drawn.lines = shot.lines(area);
        Ok(())
    }

    pub fn reset_prefix(&mut self) {
        self.input.reset_prefix();
    }

    pub fn input(&mut self, event: &Event) -> Action {
        // Input can leave scrollback even when the child does not echo it.
        let scrolled = matches!(self.emulator.is_viewport_active(), Ok(false));
        let action = match self.input.handle(&mut self.emulator, event) {
            Ok(action) => action,
            Err(e) => {
                self.warning = Some(format!("Input failed · {e}"));
                return Action::Redraw;
            }
        };
        if let Action::Write(bytes) = action {
            if self.writer.try_send(bytes).is_err() {
                self.warning = Some("Terminal busy · input not sent".into());
                return Action::Redraw;
            }
            if scrolled {
                self.hold.borrow_mut().dirty = true;
            }
            if self.warning.take().is_some() || scrolled {
                return Action::Redraw;
            }
            return Action::Ignore;
        }
        if matches!(action, Action::Redraw) {
            self.hold.borrow_mut().dirty = true;
        }
        action
    }
}

fn hold(term: &mut Emulator) -> ghostty_vt::error::Result<Rc<RefCell<Hold>>> {
    let hold = Rc::new(RefCell::new(Hold {
        renderer: render::Renderer::new()?,
        visible: true,
        shot: None,
        cached: None,
        dirty: true,
    }));
    let state = hold.clone();
    term.set_render_hold(Some(Box::new(move |term, held| {
        let Ok(mut hold) = state.try_borrow_mut() else {
            return;
        };
        hold.shot = None;
        hold.dirty = true;
        if held && hold.visible {
            // Without a capture the pane shows the unfinished frame instead.
            hold.shot = hold
                .renderer
                .capture(term)
                .ok()
                .map(|s| (Instant::now(), s));
        }
    })));
    Ok(hold)
}

fn drain(term: &mut Emulator) -> (Vec<u8>, Vec<TerminalAlert>) {
    // The answer to a query for the clipboard capability (XTGETTCAP Ms).
    const CLIPBOARD: &[u8] = b"\x1bP1+r4D73=";
    let mut bytes = Vec::new();
    let mut alerts = Vec::new();
    for event in term.events() {
        match event {
            // Programs would copy into the void, since writes are denied.
            VtEvent::PtyWrite(reply) if reply.starts_with(CLIPBOARD) => {
                bytes.extend_from_slice(b"\x1bP0+r4D73\x1b\\");
            }
            VtEvent::PtyWrite(mut reply) => bytes.append(&mut reply),
            VtEvent::Bell => alerts.push(TerminalAlert::Bell),
            VtEvent::DesktopNotification { title, body } => {
                alerts.push(TerminalAlert::Notification { title, body });
            }
            _ => {}
        }
    }
    (bytes, alerts)
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take()
            && let Ok(None) = child.try_wait()
            && child.kill().is_ok()
        {
            // The system can hold a killed program until its last output is
            // read or the PTY closes, which happens after this returns.
            let _ = thread::Builder::new()
                .name("naive-pty-exit".into())
                .spawn(move || child.wait());
        }
    }
}

pub(super) use input::Action;

#[cfg(test)]
mod tests {
    use super::*;

    fn replies(term: &mut Emulator) -> Vec<u8> {
        drain(term).0
    }

    #[test]
    fn emulator_replies_to_queries_without_forwarding_terminal_controls() {
        let mut term = emulator(size(Size::new(80, 25))).unwrap();
        term.vt_write(b"hello\x1b[6n\x1b[c\x1b]52;c;?\x07");
        assert_eq!(replies(&mut term), b"\x1b[1;6R\x1b[?62;22c");
        assert!(!term.has_events());
        assert_eq!(text(&term), "hello");
    }

    #[test]
    fn programs_choose_the_cursor_shape_only_while_they_have_the_keyboard() {
        use SetCursorStyle::*;
        let mut term = emulator(size(Size::new(20, 5))).unwrap();
        let mut renderer = render::Renderer::new().unwrap();
        let area = Rect::new(0, 0, 20, 5);
        let backend = ratatui::backend::TestBackend::new(20, 5);
        let mut tui = ratatui::Terminal::new(backend).unwrap();
        let mut shape = |bytes: &str, captured| {
            term.vt_write(bytes.as_bytes());
            let mut shape = None;
            tui.draw(|frame| {
                let shot = renderer.capture(&term).unwrap();
                shape = shot.draw(frame, area, captured, &mut Vec::new());
            })
            .unwrap();
            shape
        };
        assert_eq!(shape("$ ", true), None);
        for (request, expected) in [
            ("\x1b[1 q", Some(BlinkingBlock)),
            ("\x1b[2 q", Some(SteadyBlock)),
            ("\x1b[3 q", Some(BlinkingUnderScore)),
            ("\x1b[4 q", Some(SteadyUnderScore)),
            ("\x1b[5 q", Some(BlinkingBar)),
            ("\x1b[6 q", Some(SteadyBar)),
        ] {
            assert_eq!(shape(request, true), expected);
            assert_eq!(shape("", false), None);
        }
        assert_eq!(shape("\x1b[0 q", true), None);
        // A full reset also forgets the shape.
        assert_eq!(shape("\x1b[6 q\x1bc", true), None);
    }

    #[test]
    fn an_unfinished_frame_stays_hidden_until_it_ends_or_takes_too_long() {
        let mut term = emulator(size(Size::new(10, 2))).unwrap();
        let hold = hold(&mut term).unwrap();
        let shown = |hold: &Rc<RefCell<Hold>>| {
            let hold = hold.borrow();
            let (_, shot) = hold.shot.as_ref()?;
            let backend = ratatui::backend::TestBackend::new(10, 2);
            let mut tui = ratatui::Terminal::new(backend).unwrap();
            tui.draw(|frame| {
                shot.draw(frame, frame.area(), true, &mut Vec::new());
            })
            .unwrap();
            let row = tui.backend().buffer().content[..10].iter();
            Some(row.map(|c| c.symbol()).collect::<String>())
        };
        // Both frames arrive in one read, and the second one is incomplete.
        term.vt_write(b"\x1b[?2026hone\x1b[?2026l\x1b[?2026h\x1b[2J\x1b[Htw");
        assert_eq!(shown(&hold).unwrap().trim_end(), "one");
        term.vt_write(b"o\x1b[?2026l");
        assert!(shown(&hold).is_none());
        hold.borrow_mut().visible = false;
        term.vt_write(b"\x1b[?2026h");
        assert!(shown(&hold).is_none());
    }

    #[test]
    fn programs_see_the_colors_of_the_pane_and_no_clipboard() {
        let theme = |fg, bg| {
            let mut theme = naive_ui::Theme::default();
            theme.styles.entry("text".into()).or_default().fg = Some(fg);
            theme.styles.entry("base".into()).or_default().bg = Some(bg);
            crate::palette::Palette(theme.into())
        };
        let spec = TerminalSpec {
            cwd: std::env::temp_dir(),
            argv: vec!["/bin/cat".into()],
        };
        let (tx, _rx) = mpsc::channel(8);
        let mut term = Terminal::spawn(&spec, Size::new(10, 2), tx, 1, None, None).unwrap();
        let mut ask = |palette: Option<&crate::palette::Palette>| {
            if let Some(palette) = palette {
                term.adopt(palette).unwrap();
            }
            term.emulator
                .vt_write(b"\x1b]10;?\x07\x1b]11;?\x07\x1b[?996n");
            String::from_utf8(replies(&mut term.emulator)).unwrap()
        };
        assert_eq!(ask(None), "");
        let dark = "\x1b]10;rgb:ffff/ffff/ffff\x07\x1b]11;rgb:1010/1010/1010\x07\x1b[?997;1n";
        assert_eq!(ask(Some(&theme([255; 3], [16; 3]))), dark);
        let light = "\x1b]10;rgb:0000/0000/0000\x07\x1b]11;rgb:ffff/ffff/ffff\x07\x1b[?997;2n";
        assert_eq!(ask(Some(&theme([0; 3], [255; 3]))), light);
        term.emulator.vt_write(b"\x1bP+q4d73\x1b\\");
        assert_eq!(replies(&mut term.emulator), b"\x1bP0+r4D73\x1b\\");
    }

    #[test]
    fn bells_are_limited_and_notifications_keep_their_text() {
        let spec = TerminalSpec {
            cwd: std::env::temp_dir(),
            argv: vec!["/bin/cat".into()],
        };
        let (tx, _rx) = mpsc::channel(8);
        let mut term = Terminal::spawn(&spec, Size::new(10, 2), tx, 1, None, None).unwrap();
        term.process(b"\x07\x07\x1b]777;notify;Build;Done\x07", true);
        let done = TerminalAlert::Notification {
            title: "Build".into(),
            body: "Done".into(),
        };
        assert_eq!(term.take_alerts(), [TerminalAlert::Bell, done]);
        term.process(&b"\x1b]9;again\x07".repeat(50), true);
        assert_eq!(term.take_alerts().len(), ALERTS);
    }

    #[test]
    fn graphics_follow_the_outer_terminal_across_screen_switches() {
        const QUERY: &[u8] = b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[c";
        // No outer terminal draws images yet, so programs get no answer.
        let mut term = emulator(size(Size::new(80, 25))).unwrap();
        for switch in [b"\x1b[?1049h", b"\x1b[?1049l"] {
            term.vt_write(switch);
            term.vt_write(QUERY);
            term.vt_write(b"\x1b[14t\x1b[16t");
            assert_eq!(term.kitty_image_storage_limit().unwrap(), 0);
            assert_eq!(replies(&mut term), b"\x1b[?62;22c");
        }
        // With one, programs learn the pixels of the pane and of a cell.
        let size = content_size(Size::new(80, 25), false, Some((8, 16)));
        assert_eq!((size.pixel_width, size.pixel_height), (640, 400));
        let mut term = emulator(size).unwrap();
        for switch in [b"\x1b[?1049h", b"\x1b[?1049l"] {
            term.vt_write(switch);
            term.vt_write(QUERY);
            assert_eq!(replies(&mut term), b"\x1b_Gi=31;OK\x1b\\\x1b[?62;22c");
            term.vt_write(b"\x1b[14t\x1b[16t");
            assert_eq!(replies(&mut term), b"\x1b[4;400;640t\x1b[6;16;8t");
        }
        // Neither a regular file nor a path outside the temporary directory
        // nor a missing shared memory object becomes an image.
        for medium in ["f", "t", "s"] {
            term.vt_write(
                format!("\x1b_Gi=5,s=1,v=1,a=q,t={medium},f=24;L2V0Yy9ob3N0cw==\x1b\\").as_bytes(),
            );
            let reply = String::from_utf8(replies(&mut term)).unwrap();
            assert!(reply.starts_with("\x1b_Gi=5;E"), "{reply:?}");
        }
    }

    #[test]
    fn a_running_program_gains_images_when_an_outer_terminal_draws_them() {
        let spec = TerminalSpec {
            cwd: std::env::temp_dir(),
            argv: vec!["/bin/cat".into()],
        };
        let (tx, _rx) = mpsc::channel(8);
        let mut term = Terminal::spawn(&spec, Size::new(10, 2), tx, 1, None, None).unwrap();
        let mut limit = |cell, columns| {
            term.set_cell(cell, true);
            let size = content_size(Size::new(columns, 2), false, term.cell);
            term.resize(size).unwrap();
            let pixels = (term.emulator.width_px().unwrap(), term.size.pixel_width);
            (term.emulator.kitty_image_storage_limit().unwrap(), pixels)
        };
        assert_eq!(limit(None, 12), (0, (0, 0)));
        assert_eq!(limit(Some((8, 16)), 12), (images::STORAGE, (96, 96)));
        // A font change alone reaches the program, and a text client changes nothing.
        assert_eq!(limit(Some((10, 20)), 12), (images::STORAGE, (120, 120)));
        assert_eq!(limit(None, 14), (images::STORAGE, (140, 140)));
    }

    fn text(term: &Emulator) -> String {
        use ghostty_vt::fmt::{Formatter, FormatterOptions};
        let mut bytes = Vec::new();
        Formatter::new(term, FormatterOptions::new().with_trim(true))
            .unwrap()
            .format_to(&mut bytes)
            .unwrap();
        String::from_utf8(bytes).unwrap()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_live_shell_sees_split_and_zoom_dimensions_without_restarting() {
        let spec = TerminalSpec {
            cwd: std::env::temp_dir(),
            argv: vec![
                "/bin/sh".into(),
                "-c".into(),
                "stty size; read -r line; stty size; printf '%s' \"$line\"".into(),
            ],
        };
        let (tx, mut rx) = mpsc::channel(8);
        let mut terminal = Terminal::spawn(&spec, Size::new(48, 13), tx, 1, None, None).unwrap();
        let mut output = Vec::new();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let mut resized = false;
            while let Some(chunk) = rx.recv().await {
                if chunk.bytes.is_empty() {
                    break;
                }
                output.extend_from_slice(&chunk.bytes);
                terminal.process(&chunk.bytes, true);
                if !resized && output.contains(&b'\n') {
                    terminal.resize(size(Size::new(96, 25))).unwrap();
                    terminal.input(&Event::Paste("same shell\r".into()));
                    resized = true;
                }
            }
        })
        .await
        .unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.starts_with("13 48"));
        assert!(output.contains("25 96"));
        assert!(output.ends_with("same shell"));
    }

    #[cfg(unix)]
    #[test]
    fn closing_does_not_wait_for_output_that_nobody_reads() {
        for script in ["echo ready; sleep 60", "while :; do echo busy; done"] {
            let (done, closed) = sync::channel();
            thread::spawn(move || {
                let spec = TerminalSpec {
                    cwd: std::env::temp_dir(),
                    argv: ["/bin/sh", "-c", script].map(Into::into).into(),
                };
                let (tx, mut rx) = mpsc::channel(1);
                let terminal =
                    Terminal::spawn(&spec, Size::new(80, 25), tx, 1, None, None).unwrap();
                assert!(!rx.blocking_recv().unwrap().bytes.is_empty());
                drop(rx);
                drop(terminal);
                let _ = done.send(());
            });
            let limit = std::time::Duration::from_secs(5);
            assert!(closed.recv_timeout(limit).is_ok(), "{script}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn real_pty_runs_in_the_requested_directory_and_handles_input() {
        let cwd = std::env::temp_dir().canonicalize().unwrap();
        let spec = TerminalSpec {
            cwd: cwd.clone(),
            argv: vec![
                "/bin/sh".into(),
                "-c".into(),
                "test -t 0 && test -t 1 && read -r word && printf 'cwd=%s %s' \"$PWD\" \"$word\""
                    .into(),
            ],
        };
        let (tx, mut rx) = mpsc::channel(8);
        let mut terminal = Terminal::spawn(&spec, Size::new(180, 20), tx, 1, None, None).unwrap();
        terminal.input(&Event::Paste("hello\r".into()));
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while let Some(chunk) = rx.recv().await {
                if chunk.bytes.is_empty() {
                    break;
                }
                terminal.process(&chunk.bytes, true);
            }
        })
        .await
        .unwrap();
        assert!(text(&terminal.emulator).contains(&format!("cwd={} hello", cwd.display())));
    }
}
