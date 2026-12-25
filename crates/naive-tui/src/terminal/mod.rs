//! One PTY and emulator per live command. Only the outer TUI writes to stdout.
mod input;
mod render;
mod title;

use std::{
    env,
    io::{self, Read, Write},
    sync::mpsc as sync,
    thread,
};

use crossterm::{cursor::SetCursorStyle, event::Event};
use ghostty_vt::{
    Event as VtEvent, Terminal as Emulator, TerminalOptions,
    terminal::{ClipboardWritePolicy, CursorStyle},
};
use naive_client::TerminalSpec;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use ratatui::{
    Frame,
    layout::{Rect, Size},
};
use tokio::sync::mpsc;

pub struct TerminalOutput {
    pub(super) id: u64,
    // An empty chunk ends the stream, after all previous output.
    pub(super) bytes: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Presentation {
    Fullscreen,
    Window { captured: bool },
}

pub(super) struct Terminal {
    /// Present until the terminal closes.
    child: Option<Box<dyn Child + Send + Sync>>,
    master: Box<dyn MasterPty + Send>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    foreground: Option<(i32, String, std::time::Instant)>,
    emulator: Emulator,
    renderer: render::Renderer,
    input: input::Input,
    writer: sync::SyncSender<Vec<u8>>,
    size: PtySize,
    warning: Option<String>,
}

fn size(area: Size) -> PtySize {
    content_size(area, false)
}

fn content_size(area: Size, bar: bool) -> PtySize {
    PtySize {
        rows: area.height.saturating_sub(u16::from(bar)).max(1),
        cols: area.width.max(1),
        ..Default::default()
    }
}

fn emulator(size: PtySize) -> ghostty_vt::error::Result<Emulator> {
    let mut term = Emulator::new(TerminalOptions {
        cols: size.cols,
        rows: size.rows,
        ..Default::default()
    })?;
    term.set_scrollback_max_lines(Some(2000))?;
    // Embedded programs only draw cells. Never claim image support or
    // let the embedded program access files or the host clipboard via VT.
    term.set_kitty_image_storage_limit(0)?
        .set_kitty_image_from_file_allowed(false)?
        .set_kitty_image_temp_file_dir(None)?
        .set_kitty_image_from_shared_mem_allowed(false)?;
    term.set_clipboard_write_policy(ClipboardWritePolicy::Deny);
    term.set_size_reports(false);
    // Programs cannot request a hollow block, so it marks a cursor whose shape
    // is still up to the outer terminal.
    term.set_default_cursor_style(Some(CursorStyle::BlockHollow))?;
    Ok(term)
}

impl Terminal {
    pub fn spawn(
        spec: &TerminalSpec,
        area: Size,
        output: mpsc::Sender<TerminalOutput>,
        id: u64,
        control: Option<&std::path::Path>,
    ) -> io::Result<Self> {
        let size = size(area);
        let emulator = emulator(size).map_err(io::Error::other)?;
        let renderer = render::Renderer::new().map_err(io::Error::other)?;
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
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let program = cmd
            .get_argv()
            .first()
            .and_then(|path| std::path::Path::new(path).file_name())
            .map(|name| name.to_string_lossy().into_owned());
        let child = pair.slave.spawn_command(cmd).map_err(io::Error::other)?;
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let foreground = child
            .process_id()
            .zip(program)
            .map(|(pid, name)| (pid as i32, name, std::time::Instant::now()));
        drop(pair.slave);

        // Neither a long paste nor a busy background command should block the UI.
        let (tx, rx) = sync::sync_channel::<Vec<u8>>(256);
        let terminal = Self {
            child: Some(child),
            master: pair.master,
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            foreground,
            emulator,
            renderer,
            input,
            writer: tx,
            size,
            warning: None,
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

    pub fn process(&mut self, bytes: &[u8]) {
        self.emulator.vt_write(bytes);
        self.flush_replies();
    }

    fn flush_replies(&mut self) {
        // Drain even when hidden. Only replies to the child may leave the emulator.
        let bytes = replies(&mut self.emulator);
        if !bytes.is_empty() && self.writer.try_send(bytes).is_err() {
            self.warning = Some("Terminal busy · reply not sent".into());
        }
    }

    fn resize(&mut self, size: PtySize) -> io::Result<()> {
        if self.size == size {
            return Ok(());
        }
        self.master.resize(size).map_err(io::Error::other)?;
        self.emulator
            .resize(size.cols, size.rows, 0, 0)
            .map_err(io::Error::other)?;
        self.size = size;
        self.flush_replies();
        Ok(())
    }

    /// Return the shape the program chose for the cursor placed here, if any.
    pub fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        spec: &TerminalSpec,
        presentation: Presentation,
        palette: &crate::palette::Palette,
    ) -> Option<SetCursorStyle> {
        let bar = presentation == Presentation::Fullscreen || self.warning.is_some();
        let cursor = !matches!(presentation, Presentation::Window { captured: false });
        if let Err(e) = self.resize(content_size(area.as_size(), bar)) {
            self.warning = Some(format!("Resize failed · {e}"));
        }
        let shape = match self.renderer.draw(frame, area, &self.emulator, cursor) {
            Ok(shape) => shape,
            Err(e) => {
                self.warning = Some(format!("Render failed · {e}"));
                None
            }
        };
        if presentation == Presentation::Fullscreen || self.warning.is_some() {
            render::bar(frame, area, spec, self.warning.as_deref(), palette);
        }
        shape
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
            if self.warning.take().is_some() || scrolled {
                return Action::Redraw;
            }
            return Action::Ignore;
        }
        action
    }
}

fn replies(term: &mut Emulator) -> Vec<u8> {
    let mut bytes = Vec::new();
    for event in term.events() {
        if let VtEvent::PtyWrite(mut reply) = event {
            bytes.append(&mut reply);
        }
    }
    bytes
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
        let backend = ratatui::backend::TestBackend::new(20, 5);
        let mut tui = ratatui::Terminal::new(backend).unwrap();
        let mut shape = |bytes: &str, captured| {
            term.vt_write(bytes.as_bytes());
            let mut shape = None;
            tui.draw(|frame| {
                shape = renderer.draw(frame, frame.area(), &term, captured).unwrap();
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
    fn graphics_stay_disabled_across_screen_switches() {
        let mut term = emulator(size(Size::new(80, 25))).unwrap();
        for switch in [b"\x1b[?1049h", b"\x1b[?1049l"] {
            term.vt_write(switch);
            term.vt_write(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[c");
            assert_eq!(term.kitty_image_storage_limit().unwrap(), 0);
            assert_eq!(replies(&mut term), b"\x1b[?62;22c");
        }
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
        let mut terminal = Terminal::spawn(&spec, Size::new(48, 13), tx, 1, None).unwrap();
        let mut output = Vec::new();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let mut resized = false;
            while let Some(chunk) = rx.recv().await {
                if chunk.bytes.is_empty() {
                    break;
                }
                output.extend_from_slice(&chunk.bytes);
                terminal.process(&chunk.bytes);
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
                let terminal = Terminal::spawn(&spec, Size::new(80, 25), tx, 1, None).unwrap();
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
        let mut terminal = Terminal::spawn(&spec, Size::new(180, 20), tx, 1, None).unwrap();
        terminal.input(&Event::Paste("hello\r".into()));
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while let Some(chunk) = rx.recv().await {
                if chunk.bytes.is_empty() {
                    break;
                }
                terminal.process(&chunk.bytes);
            }
        })
        .await
        .unwrap();
        assert!(text(&terminal.emulator).contains(&format!("cwd={} hello", cwd.display())));
    }
}
