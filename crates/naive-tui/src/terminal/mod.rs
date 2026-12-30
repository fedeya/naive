//! One PTY and emulator per live command. Only the outer TUI writes to stdout.
mod images;
mod input;
mod render;
mod title;

use std::{
    cell::RefCell,
    io,
    rc::Rc,
    sync::mpsc::TrySendError,
    time::{Duration, Instant},
};

use crossterm::{cursor::SetCursorStyle, event::Event};
use ghostty_vt::{
    Event as VtEvent, Terminal as Emulator, TerminalOptions, focus,
    screen::Screen,
    snapshot,
    style::RgbColor,
    terminal::{ClipboardWritePolicy, ColorScheme, CursorStyle, Mode, ScrollViewport},
};
use naive_client::{TerminalAlert, TerminalScroll, TerminalSpec};
use naive_pty::{PtyEvent, PtyHost, PtySize, PtySpec};
use ratatui::{
    Frame,
    layout::{Position, Rect, Size},
    style::Color,
};
use tokio::sync::mpsc;

use crate::decoration::Decorated;

pub struct TerminalOutput {
    pub(super) id: u64,
    pub(super) bytes: Vec<u8>,
}

const HOLD: Duration = Duration::from_secs(1);
const BELL: Duration = Duration::from_millis(250);
const FRAME: Duration = Duration::from_millis(7);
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

pub enum TerminalCommand {
    Write(u64, Vec<u8>),
    Resize(u64, PtySize),
}
enum Endpoint {
    Local(std::sync::Arc<PtyHost>),
    Shared(u64, mpsc::UnboundedSender<TerminalCommand>),
}
impl Endpoint {
    fn foreground_process(&self) -> Option<String> {
        match self {
            Self::Local(p) => p.foreground_process(),
            Self::Shared(..) => None,
        }
    }
    fn write(&self, bytes: Vec<u8>) -> Result<(), TrySendError<Vec<u8>>> {
        match self {
            Self::Local(p) => p.write(bytes),
            Self::Shared(id, tx) => tx
                .send(TerminalCommand::Write(*id, bytes))
                .map_err(|_| TrySendError::Disconnected(vec![])),
        }
    }
    #[cfg(test)]
    fn snapshot(&self) -> naive_pty::PtySnapshot {
        let Self::Local(p) = self else { unreachable!() };
        p.snapshot()
    }
}
fn color_scheme(bg: Option<RgbColor>) -> Option<ColorScheme> {
    bg.map(|RgbColor { r, g, b }| {
        let light = 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b);
        if light > 127_500 {
            ColorScheme::Light
        } else {
            ColorScheme::Dark
        }
    })
}

pub struct Responder(Emulator, Option<ColorScheme>, Option<Instant>);
impl Responder {
    pub fn new(size: PtySize) -> io::Result<Self> {
        let mut term = emulator(size).map_err(io::Error::other)?;
        term.set_continuation_max_bytes(64 << 20)
            .map_err(io::Error::other)?;
        Ok(Self(term, None, None))
    }
    pub fn colors(&mut self, fg: Option<[u8; 3]>, bg: Option<[u8; 3]>) -> io::Result<Vec<u8>> {
        let rgb = |[r, g, b]: [u8; 3]| RgbColor { r, g, b };
        let bg = bg.map(rgb);
        self.0
            .set_default_fg_color(fg.map(rgb))
            .map_err(io::Error::other)?
            .set_default_bg_color(bg)
            .map_err(io::Error::other)?;
        let scheme = color_scheme(bg);
        let mut bytes = [0; 16];
        if self.1 != scheme {
            self.1 = scheme;
            self.0.set_color_scheme(scheme);
            if let Some(scheme) = scheme
                && self.0.mode(Mode::COLOR_SCHEME_REPORT).unwrap_or(false)
                && let Ok(n) = scheme.encode_report(&mut bytes)
            {
                return Ok(bytes[..n].to_vec());
            }
        }
        Ok(vec![])
    }
    pub fn process(&mut self, bytes: &[u8]) -> (Vec<u8>, Vec<TerminalAlert>) {
        self.0.vt_write(bytes);
        let (reply, mut alerts) = drain(&mut self.0);
        limit_alerts(&mut alerts, &mut self.2);
        (reply, alerts)
    }
    pub fn resize(&mut self, size: PtySize) {
        let (w, h) = cell(size);
        let _ = self.0.resize(size.cols, size.rows, w, h);
        if w > 0 && h > 0 {
            let _ = images::enable(&mut self.0);
        }
    }
    pub fn snapshot(&self, limit: usize) -> io::Result<Vec<u8>> {
        self.checkpoint(limit).map_err(io::Error::other)
    }

    fn checkpoint(&self, limit: usize) -> ghostty_vt::error::Result<Vec<u8>> {
        use ghostty_vt::error::Error;
        let mut output = Checkpoint {
            bytes: Vec::new(),
            limit,
        };
        match snapshot::encode_to(&self.0, &mut output) {
            Ok(()) => return Ok(output.bytes),
            Err(Error::IoError) => {}
            Err(Error::LimitExceeded | Error::InvalidValue) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        }
        let mut decoder = snapshot::Decoder::from_slice(&output.bytes);
        decoder.set_retain_continuation(true)?;
        let Ok(term) = decoder.ready() else {
            return Ok(Vec::new());
        };
        term.set_kitty_image_storage_limit(0)?;
        let compact = snapshot::encode(term)?;
        if compact.len() <= limit {
            Ok(compact.to_vec())
        } else {
            Ok(Vec::new())
        }
    }
}

struct Checkpoint {
    bytes: Vec<u8>,
    limit: usize,
}

impl io::Write for Checkpoint {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let n = bytes.len().min(self.limit - self.bytes.len());
        self.bytes.extend_from_slice(&bytes[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) struct Terminal {
    pty: Rc<Endpoint>,
    pub(super) screen_read: bool,
    proposed: Option<PtySize>,
    emulator: Emulator,
    hold: Rc<RefCell<Hold>>,
    input: input::Input,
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
pub(super) fn content_size(area: Size, bar: bool, cell: Option<(u16, u16)>) -> PtySize {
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
    let (width, height) = cell(size);
    if width > 0 && height > 0 {
        term.resize(size.cols, size.rows, width, height)?;
    }
    configure(&mut term, size)?;
    Ok(term)
}

fn restore(size: PtySize, bytes: &[u8]) -> ghostty_vt::error::Result<Emulator> {
    if bytes.is_empty() {
        return emulator(size);
    }
    let mut term = snapshot::Decoder::from_slice(bytes).decode()?;
    configure(&mut term, size)?;
    Ok(term)
}

fn configure(term: &mut Emulator, size: PtySize) -> ghostty_vt::error::Result<()> {
    term.set_scrollback_max_lines(Some(2000))?;
    term.set_kitty_image_from_file_allowed(false)?
        .set_kitty_image_temp_file_dir(None)?
        .set_kitty_image_from_shared_mem_allowed(false)?;
    term.set_clipboard_write_policy(ClipboardWritePolicy::Deny);
    term.set_size_reports(false);
    term.set_default_cursor_style(Some(CursorStyle::BlockHollow))?;
    let (width, height) = cell(size);
    if width > 0 && height > 0 {
        images::configure(term)?;
    } else {
        term.set_kitty_image_storage_limit(0)?;
    }
    Ok(())
}

impl Terminal {
    pub(super) fn shared(
        id: u64,
        size: PtySize,
        tx: mpsc::UnboundedSender<TerminalCommand>,
        bytes: &[u8],
    ) -> io::Result<Self> {
        let mut emulator = restore(size, bytes).map_err(io::Error::other)?;
        drain(&mut emulator);
        let hold = hold(&mut emulator).map_err(io::Error::other)?;
        Ok(Self {
            pty: Rc::new(Endpoint::Shared(id, tx)),
            proposed: None,
            screen_read: false,
            emulator,
            hold,
            input: input::Input::new().map_err(io::Error::other)?,
            size,
            cell: None,
            warning: None,
            focused: false,
            default_colors: None,
            scheme: None,
            alerts: vec![],
            last_bell: None,
            started: Instant::now(),
        })
    }
    pub(super) fn viewport_offset(&self) -> Option<u64> {
        if self.emulator.is_viewport_active().unwrap_or(true) {
            return None;
        }
        self.emulator.scrollbar().ok().map(|bar| bar.offset)
    }
    pub(super) fn restore_viewport(&mut self, offset: u64) {
        if self.emulator.active_screen().ok() != Some(Screen::Primary) {
            return;
        }
        let Ok(bar) = self.emulator.scrollbar() else {
            return;
        };
        let delta = offset.min(bar.offset) as isize - bar.offset as isize;
        if delta < 0 {
            self.emulator.scroll_viewport(ScrollViewport::Delta(delta));
            self.hold.borrow_mut().dirty = true;
        }
    }
    pub(super) fn resume_view(&mut self, old: &Self) {
        self.proposed = old.proposed;
        self.focused = old.focused;
        if let Some(offset) = old.viewport_offset() {
            self.restore_viewport(offset);
        }
    }
    pub fn close(&self) {
        if let Endpoint::Local(host) = &*self.pty {
            let host = std::sync::Arc::clone(host);
            tokio::task::spawn_blocking(move || host.close());
        }
    }

    pub fn bind(
        self,
        app: &mut naive_client::App,
        resource: naive_client::ResourceId,
    ) -> crate::Child {
        let child = Rc::new(RefCell::new(self));
        let weak = Rc::downgrade(&child);
        app.set_terminal_text(resource, move || {
            weak.upgrade()?.try_borrow_mut().ok()?.text()
        });
        child
    }

    fn text(&mut self) -> Option<String> {
        use ghostty_vt::{
            fmt::{Formatter, FormatterOptions},
            selection::Selection,
            terminal::{Point, PointCoordinate},
        };
        self.screen_read = true;
        let term = &self.emulator;
        let point = |x, y| term.grid_ref(Point::Active(PointCoordinate { x, y })).ok();
        let end = point(
            term.cols().ok()?.checked_sub(1)?,
            u32::from(term.rows().ok()?.checked_sub(1)?),
        )?;
        let selection = Selection::new(point(0, 0)?, end, false);
        let options = FormatterOptions::new()
            .with_trim(true)
            .with_unwrap(true)
            .with_selection(&selection);
        let mut bytes = Vec::new();
        Formatter::new(term, options)
            .ok()?
            .format_to(&mut bytes)
            .ok()?;
        String::from_utf8(bytes).ok()
    }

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
        let spec = PtySpec {
            cwd: spec.cwd.clone(),
            argv: spec.argv.clone(),
            control: control.map(Into::into),
        };
        let pty = PtyHost::spawn(id, spec, size, move |id, event| {
            let bytes = match event {
                PtyEvent::Output { bytes, .. } => bytes,
                PtyEvent::Resized { .. } => return,
                PtyEvent::Exited { .. } => Vec::new(),
            };
            let _ = output.blocking_send(TerminalOutput { id, bytes });
        })?;
        Ok(Self {
            pty: Rc::new(Endpoint::Local(std::sync::Arc::new(pty))),
            proposed: None,
            screen_read: false,
            emulator,
            hold,
            input,
            size,
            cell,
            warning: None,
            focused: false,
            default_colors: None,
            scheme: None,
            alerts: Vec::new(),
            last_bell: None,
            started: Instant::now(),
        })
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
        if focused && let Some(size) = self.proposed.take() {
            let _ = self.resize(size);
        }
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
            let _ = self.pty.write(bytes[..len].to_vec());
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
        let scheme = color_scheme(bg);
        if self.scheme != scheme {
            self.scheme = scheme;
            self.emulator.set_color_scheme(scheme);
            if let Some(scheme) = scheme
                && matches!(&*self.pty, Endpoint::Local(_))
            {
                self.report(Mode::COLOR_SCHEME_REPORT, |bytes| {
                    scheme.encode_report(bytes)
                });
            }
        }
        Ok(())
    }

    fn flush_replies(&mut self) {
        let (bytes, mut alerts) = drain(&mut self.emulator);
        limit_alerts(&mut alerts, &mut self.last_bell);
        self.alerts
            .extend(alerts.into_iter().take(ALERTS - self.alerts.len()));
        if matches!(&*self.pty, Endpoint::Local(_))
            && !bytes.is_empty()
            && let Err(TrySendError::Full(_)) = self.pty.write(bytes)
        {
            self.warning = Some("Terminal busy · reply not sent".into());
        }
    }

    fn resize(&mut self, size: PtySize) -> io::Result<()> {
        if let Endpoint::Shared(id, tx) = &*self.pty {
            if self.proposed != Some(size) {
                tx.send(TerminalCommand::Resize(*id, size))
                    .map_err(io::Error::other)?;
                self.proposed = Some(size);
            }
            return Ok(());
        }
        if self.size == size {
            return Ok(());
        }
        let Endpoint::Local(pty) = &*self.pty else {
            unreachable!()
        };
        match pty.resize(size) {
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
            result => result?,
        }
        self.resize_grid(size)
    }
    pub(super) fn resize_grid(&mut self, size: PtySize) -> io::Result<()> {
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
        cursor: impl FnOnce(Position) -> bool,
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
        cursor: impl FnOnce(Position) -> bool,
        drawn: &mut Drawn,
    ) -> ghostty_vt::error::Result<()> {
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
        let scrolled = matches!(self.emulator.is_viewport_active(), Ok(false));
        let action = match self.input.handle(&mut self.emulator, event) {
            Ok(action) => action,
            Err(e) => {
                self.warning = Some(format!("Input failed · {e}"));
                return Action::Redraw;
            }
        };
        if let Action::Write(bytes) = action {
            if let Some(size) = self.proposed
                && size != self.size
            {
                self.proposed = None;
                let _ = self.resize(size);
            }
            if let Err(TrySendError::Full(_)) = self.pty.write(bytes) {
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
            hold.shot = hold
                .renderer
                .capture(term)
                .ok()
                .map(|s| (Instant::now(), s));
        }
    })));
    Ok(hold)
}

fn limit_alerts(alerts: &mut Vec<TerminalAlert>, last_bell: &mut Option<Instant>) {
    alerts.retain(|alert| {
        if *alert != TerminalAlert::Bell {
            return true;
        }
        if last_bell.is_some_and(|at| at.elapsed() < BELL) {
            return false;
        }
        *last_bell = Some(Instant::now());
        true
    });
    alerts.truncate(ALERTS);
}

fn drain(term: &mut Emulator) -> (Vec<u8>, Vec<TerminalAlert>) {
    const CLIPBOARD: &[u8] = b"\x1bP1+r4D73=";
    let mut bytes = Vec::new();
    let mut alerts = Vec::new();
    for event in term.events() {
        match event {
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

pub(super) use input::Action;

#[cfg(test)]
mod tests {
    use super::*;

    fn replies(term: &mut Emulator) -> Vec<u8> {
        drain(term).0
    }

    #[test]
    fn responder_answers_osc_colors_and_scheme_from_controller() {
        let mut responder = Responder::new(size(Size::new(80, 25))).unwrap();
        responder.colors(Some([255; 3]), Some([16; 3])).unwrap();
        assert_eq!(
            responder
                .process(b"\x1b]10;?\x07\x1b]11;?\x07\x1b[?996n\x1b[?2031h")
                .0,
            b"\x1b]10;rgb:ffff/ffff/ffff\x07\x1b]11;rgb:1010/1010/1010\x07\x1b[?997;1n"
        );
        assert_eq!(
            responder.colors(Some([0; 3]), Some([255; 3])).unwrap(),
            b"\x1b[?997;2n"
        );
    }

    fn reattach(responder: &Responder, grid: PtySize, limit: usize) -> Terminal {
        let (tx, _) = mpsc::unbounded_channel();
        Terminal::shared(1, grid, tx, &responder.snapshot(limit).unwrap()).unwrap()
    }

    #[test]
    fn checkpoint_restores_shell_and_history_after_leaving_alternate_screen() {
        let grid = size(Size::new(40, 5));
        let mut responder = Responder::new(grid).unwrap();
        for i in 0..100 {
            responder.process(format!("record-{i:02}\r\n").as_bytes());
        }
        let shell = text(&responder.0);
        assert!(shell.contains("record-00") && shell.contains("record-99"));
        responder.process(b"\x1b[?1049h\x1b[Heditor");
        let mut viewer = reattach(&responder, grid, 64 << 20);
        assert_eq!(text(&viewer.emulator), "editor");
        viewer.process(b"\x1b[?1049l", true);
        assert_eq!(viewer.emulator.scrollback_rows().unwrap(), 96);
        assert_eq!(text(&viewer.emulator), shell);
    }

    #[test]
    fn checkpoint_restores_origin_inside_scrolling_region() {
        let grid = size(Size::new(40, 10));
        let mut responder = Responder::new(grid).unwrap();
        responder.process(b"\x1b[4;8r\x1b[?6h");
        let mut viewer = reattach(&responder, grid, 64 << 20);
        viewer.process(b"\x1b[2;1Hrelative", true);
        assert_eq!(viewer.emulator.cursor_y().unwrap(), 4);
        assert_eq!(text(&viewer.emulator).lines().nth(4), Some("relative"));
    }

    #[test]
    fn checkpoint_resumes_incomplete_cursor_position() {
        let grid = size(Size::new(40, 10));
        let mut responder = Responder::new(grid).unwrap();
        responder.process(b"\x1b[6;");
        let mut viewer = reattach(&responder, grid, 64 << 20);
        viewer.process(b"3H!", true);
        assert_eq!(viewer.emulator.cursor_y().unwrap(), 5);
        assert_eq!(viewer.emulator.cursor_x().unwrap(), 3);
    }

    #[test]
    fn checkpoint_restores_inline_image_pixels_and_placement() {
        let grid = content_size(Size::new(40, 10), false, Some((8, 16)));
        let mut responder = Responder::new(grid).unwrap();
        responder.process(b"\x1b_Ga=T,f=24,s=1,v=1,i=7;AQID\x1b\\");
        responder.process(b"\x1b[?1049h");
        let mut viewer = reattach(&responder, grid, 64 << 20);
        viewer.process(b"\x1b[?1049l", true);
        assert_eq!(
            viewer.emulator.kitty_image_storage_limit().unwrap(),
            images::STORAGE
        );
        assert!(!viewer.emulator.is_kitty_image_from_file_allowed().unwrap());
        assert!(
            viewer
                .emulator
                .is_kitty_image_from_shared_mem_allowed()
                .unwrap()
        );
        let graphics = viewer.emulator.kitty_graphics().unwrap();
        assert_eq!(graphics.image(7).unwrap().data().unwrap(), &[1, 2, 3]);
        let shot = viewer
            .hold
            .borrow_mut()
            .renderer
            .capture(&viewer.emulator)
            .unwrap();
        assert_eq!(shot.images(Rect::new(0, 0, 40, 10)).len(), 1);
    }

    #[test]
    fn oversized_checkpoint_keeps_both_screens_without_image_pixels() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let grid = content_size(Size::new(40, 10), false, Some((8, 16)));
        let mut responder = Responder::new(grid).unwrap();
        let data = STANDARD.encode([42; 32 * 32 * 3]);
        responder.process(
            format!(
                "shell\x1b[?1049h\x1b[Heditor\x1b_Ga=T,f=24,s=32,v=32,i=7;{data}\x1b\\\x1b[?1049"
            )
            .as_bytes(),
        );
        assert!(responder.snapshot(64 << 20).unwrap().len() > 2048);
        let mut viewer = reattach(&responder, grid, 2048);
        assert!(viewer.emulator.kitty_graphics().unwrap().image(7).is_none());
        assert_eq!(text(&viewer.emulator), "editor");
        viewer.process(b"l", true);
        assert_eq!(text(&viewer.emulator), "shell");
        let mut blank = reattach(&responder, grid, 1);
        blank.process(b"live", true);
        assert_eq!(text(&blank.emulator), "live");
    }

    #[test]
    fn keyboard_cursor_and_margins_survive_truncated_replay() {
        let grid = size(Size::new(80, 25));
        let mut responder = Responder::new(grid).unwrap();
        responder.process(b"\x1b[>31u\x1b=\x1b[?2031h\x1b[6 q\x1b[3;20r");
        responder.process(&vec![b'x'; (1 << 20) + 100]);
        let mut viewer = reattach(&responder, grid, 64 << 20).emulator;
        assert_eq!(viewer.kitty_keyboard_flags().unwrap().bits(), 31);
        assert!(viewer.mode(Mode::KEYPAD_KEYS).unwrap());
        assert!(viewer.mode(Mode::COLOR_SCHEME_REPORT).unwrap());
        assert_eq!(
            render::cursor_shape(
                &ghostty_vt::RenderState::new()
                    .unwrap()
                    .update(&viewer)
                    .unwrap()
            )
            .unwrap(),
            Some(SetCursorStyle::SteadyBar)
        );
        viewer.vt_write(b"\x1b[20;1H\n");
        assert_eq!(viewer.cursor_y().unwrap(), 19);
    }

    #[test]
    fn reattach_preserves_static_rows_and_cursor_after_a_megabyte_of_updates() {
        let grid = size(Size::new(80, 25));
        let mut responder = Responder::new(grid).unwrap();
        responder.process(b"\x1b[?1049h\x1b[HHEADER\x1b[25;1HFOOTER");
        responder.process(&b"\x1b[12;1Hupdating".repeat(90000));
        let (tx, _) = mpsc::unbounded_channel();
        let viewer = Terminal::shared(1, grid, tx, &responder.snapshot(4096).unwrap()).unwrap();
        let screen = text(&viewer.emulator);
        assert_eq!(screen.lines().next(), Some("HEADER"));
        assert_eq!(screen.lines().nth(24), Some("FOOTER"));
        assert_eq!(viewer.emulator.cursor_y().unwrap(), 11);
        assert_eq!(viewer.emulator.cursor_x().unwrap(), 8);
    }

    #[test]
    fn checkpoint_drops_whole_history_rows_before_visible_content() {
        let grid = size(Size::new(40, 5));
        let mut responder = Responder::new(grid).unwrap();
        for i in 0..1900 {
            responder.process(format!("record-{i:02}\r\n").as_bytes());
        }
        let viewer = reattach(&responder, grid, 64 << 20).emulator;
        assert_eq!(text(&viewer), text(&responder.0));
        let limited = responder.snapshot(16 << 10).unwrap();
        assert!(limited.len() <= 16 << 10);
        let (tx, _) = mpsc::unbounded_channel();
        let viewer = Terminal::shared(1, grid, tx, &limited).unwrap().emulator;
        assert!(viewer.scrollback_rows().unwrap() < responder.0.scrollback_rows().unwrap());
        assert!(viewer.scrollback_rows().unwrap() > 0);
        assert!(text(&responder.0).ends_with(&text(&viewer)));
        assert_eq!(viewer.cursor_y().unwrap(), 4);
    }

    #[test]
    fn late_viewers_recover_modes_without_repeating_replies_or_alerts() {
        let grid = size(Size::new(80, 25));
        let mut responder = Responder::new(grid).unwrap();
        responder.process(b"\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[?25l\x1b[?2004h");
        responder.process(&vec![b'x'; (1 << 20) + 80]);
        let (reply, alerts) = responder.process(b"\x07\x1b[c\x1b[6n");
        assert!(!reply.is_empty());
        assert_eq!(alerts, [TerminalAlert::Bell]);
        let replay = responder.snapshot(64 << 20).unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut viewer = Terminal::shared(1, grid, tx, &replay).unwrap();
        for mode in [
            Mode::ALT_SCREEN_SAVE,
            Mode::BUTTON_MOUSE,
            Mode::SGR_MOUSE,
            Mode::BRACKETED_PASTE,
        ] {
            assert!(viewer.emulator.mode(mode).unwrap(), "{mode:?}");
        }
        assert!(!viewer.emulator.mode(Mode::CURSOR_VISIBLE).unwrap());
        assert!(viewer.take_alerts().is_empty());
        viewer.process(b"\x1b[c\x1b[6n\x1b[?2026h", true);
        assert!(viewer.hold.borrow().shot.is_some());
        assert!(rx.try_recv().is_err());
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
                shape = shot.draw(frame, area, |_| captured, &mut Vec::new());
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
                shot.draw(frame, frame.area(), |_| true, &mut Vec::new());
            })
            .unwrap();
            let row = tui.backend().buffer().content[..10].iter();
            Some(row.map(|c| c.symbol()).collect::<String>())
        };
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
            host: None,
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
            host: None,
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
        let mut term = emulator(size(Size::new(80, 25))).unwrap();
        for switch in [b"\x1b[?1049h", b"\x1b[?1049l"] {
            term.vt_write(switch);
            term.vt_write(QUERY);
            term.vt_write(b"\x1b[14t\x1b[16t");
            assert_eq!(term.kitty_image_storage_limit().unwrap(), 0);
            assert_eq!(replies(&mut term), b"\x1b[?62;22c");
        }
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
            host: None,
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
            host: None,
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
            let (done, closed) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let spec = TerminalSpec {
                    host: None,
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
            host: None,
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
        terminal.resize(size(Size::new(80, 24))).unwrap();
        terminal.process(b"\x1b[6n", true);
        assert!(terminal.warning.is_none());
        terminal.input(&Event::Paste("late input".into()));
        assert!(terminal.warning.is_none());
        let snapshot = terminal.pty.snapshot();
        let mut attached = emulator(snapshot.size).unwrap();
        attached.vt_write(&snapshot.bytes);
        assert_eq!(text(&attached), text(&terminal.emulator));
    }

    #[test]
    fn detach_and_reattach_preserves_client_terminal_scroll_position() {
        let grid = size(Size::new(40, 5));
        let mut responder = Responder::new(grid).unwrap();
        for i in 0..40 {
            responder.process(format!("line-{i:02}\r\n").as_bytes());
        }
        let mut tui = crate::Tui::new(mpsc::channel(1).1);
        let (tx, _) = mpsc::unbounded_channel();
        let mut app = naive_client::App::default();
        let bytes = responder.snapshot(64 << 20).unwrap();
        tui.attach_terminal(&mut app, 7, grid, tx.clone(), &bytes)
            .unwrap();
        let resource = naive_client::ResourceId::Terminal(7);
        let mut child = tui.children[&resource].borrow_mut();
        child.scroll(TerminalScroll::Rows(-20));
        let offset = child.viewport_offset().unwrap();
        let visible_before = child.emulator.scrollbar().unwrap();
        assert_eq!(visible_before.offset, offset);
        drop(child);

        tui.detach_terminal(7);
        assert!(!tui.children.contains_key(&resource));
        for i in 40..45 {
            responder.process(format!("line-{i:02}\r\n").as_bytes());
        }
        let updated = responder.snapshot(64 << 20).unwrap();
        tui.attach_terminal(&mut app, 7, grid, tx.clone(), &updated)
            .unwrap();
        let mut restored = tui.children[&resource].borrow_mut();
        assert_eq!(restored.viewport_offset(), Some(offset));
        assert!(!restored.emulator.is_viewport_active().unwrap());

        restored.scroll(TerminalScroll::Bottom);
        assert_eq!(restored.viewport_offset(), None);
        drop(restored);
        tui.detach_terminal(7);
        tui.attach_terminal(&mut app, 7, grid, tx, &updated)
            .unwrap();
        let live = tui.children[&resource].borrow();
        assert_eq!(live.viewport_offset(), None);
        assert!(live.emulator.is_viewport_active().unwrap());
    }
}
