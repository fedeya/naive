//! Headless terminal state shared by the workspace and its attached viewers.
pub mod images;
use ghostty_vt::{
    Event as VtEvent, Terminal as Emulator, TerminalOptions, snapshot,
    style::RgbColor,
    terminal::{ClipboardWritePolicy, ColorScheme, CursorStyle, Mode},
};
use naive_core::TerminalAlert;
use naive_pty::PtySize;
use std::{
    io,
    time::{Duration, Instant},
};

const BELL: Duration = Duration::from_millis(250);
pub const ALERTS: usize = 8;

pub fn color_scheme(bg: Option<RgbColor>) -> Option<ColorScheme> {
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
    pub fn emulator(&self) -> &Emulator {
        &self.0
    }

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

pub fn cell(size: PtySize) -> (u32, u32) {
    let cell = |pixels: u16, cells: u16| u32::from(pixels / cells.max(1));
    (
        cell(size.pixel_width, size.cols),
        cell(size.pixel_height, size.rows),
    )
}

pub fn emulator(size: PtySize) -> ghostty_vt::error::Result<Emulator> {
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

pub fn restore(size: PtySize, bytes: &[u8]) -> ghostty_vt::error::Result<Emulator> {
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

pub fn limit_alerts(alerts: &mut Vec<TerminalAlert>, last_bell: &mut Option<Instant>) {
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

pub fn drain(term: &mut Emulator) -> (Vec<u8>, Vec<TerminalAlert>) {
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
