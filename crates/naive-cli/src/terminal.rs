//! In-process terminal driver. Owns the local `Console`, `Painter`, and `Tui`
//! directly without intermediate framing or duplex pipes.
use std::{
    env,
    future::Future,
    io,
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
};

use crossterm::event::Event;
use naive_client::{App, Command};
use naive_tui::{
    Appearance, ClientId, Console, Events, Farewell, Input, Painter, Picture, Tui, View,
};
use ratatui::layout::Size;
use tokio::sync::{mpsc, oneshot, watch};

const CLIENT_ID: ClientId = 1;

struct Running {
    task: Pin<Box<dyn Future<Output = ()> + Send>>,
    cancel: oneshot::Sender<()>,
}

pub enum TerminalEvent {
    Command(Command),
    Redraw,
    Closed,
}

/// A terminal can report no size at all while it opens.
fn area((width, height): (u16, u16)) -> Size {
    Size::new(width.clamp(1, 1000), height.clamp(1, 1000))
}

pub struct LocalTerminal {
    tui: Tui,
    console: Option<(Console, Events)>,
    jobs: mpsc::Receiver<crate::process::Job>,
    running: Option<Running>,
    inputs: mpsc::Sender<Input>,
    pictures: watch::Receiver<Arc<Picture>>,
    painter: Painter,
    size: Size,
    cell: Option<(u16, u16)>,
    keys: bool,
    eof: bool,
    cwd: PathBuf,
    _clipboard: mpsc::Receiver<String>,
    _close: oneshot::Receiver<Farewell>,
}

impl LocalTerminal {
    pub fn open(
        appearance: Appearance,
        jobs: mpsc::Receiver<crate::process::Job>,
    ) -> io::Result<Self> {
        let cwd = env::current_dir()?;
        let size = area(Console::size()?.into());
        let cell = Console::kitty_cell();
        let (console, events) = Console::open()?;
        let (inputs, rx) = mpsc::channel(64);
        let mut tui = Tui::new(rx);
        tui.appearance = appearance;
        let mut pictures = tui.pictures();
        pictures.mark_unchanged();
        let (clipboard, _clipboard) = mpsc::channel(1);
        let (close, _close) = oneshot::channel();
        let view = View {
            size,
            cell,
            directory: cwd.clone(),
            notice: None,
            clipboard,
            close,
        };
        let _ = inputs.try_send(Input::Attach(CLIENT_ID, view));
        Ok(Self {
            tui,
            console: Some((console, events)),
            jobs,
            running: None,
            inputs,
            pictures,
            painter: Painter::new(cell),
            size,
            cell,
            keys: false,
            eof: false,
            cwd,
            _clipboard,
            _close,
        })
    }

    pub fn tui(&self) -> &Tui {
        &self.tui
    }

    pub fn tui_mut(&mut self) -> &mut Tui {
        &mut self.tui
    }

    pub fn is_attached(&self) -> bool {
        self.tui.is_attached()
    }

    pub fn directory(&self) -> &Path {
        self.tui.directory().unwrap_or(&self.cwd)
    }

    pub fn draw(&mut self, app: &mut App, runtime: &mut naive_runtime::Runtime) -> io::Result<()> {
        self.tui.draw(app, runtime);
        self.paint()
    }

    pub fn copy(&mut self, text: &str) -> io::Result<()> {
        let Some((console, _)) = &mut self.console else {
            return Err(io::Error::other("terminal is suspended"));
        };
        console.write(&naive_tui::copy(text))
    }

    fn paint(&mut self) -> io::Result<()> {
        let Some((console, _)) = &mut self.console else {
            return Ok(());
        };
        if !self.pictures.has_changed().unwrap_or(false) {
            return Ok(());
        }
        let picture = self.pictures.borrow_and_update().clone();
        self.painter.set_cell(self.cell);
        let bytes = self.painter.paint(&picture, self.size)?;
        if !bytes.is_empty() {
            console.write(&bytes)?;
        }
        if self.keys != picture.terminal_keys {
            self.keys = picture.terminal_keys;
            console.terminal_keys(self.keys)?;
        }
        Ok(())
    }

    fn forward_event(&mut self, mut event: Event) {
        if let Event::Resize(width, height) = event {
            let size = area((width, height));
            self.size = size;
            let cell = Console::kitty_cell();
            if self.cell != cell {
                self.cell = cell;
                let _ = self.inputs.try_send(Input::Cell(CLIENT_ID, cell));
            }
            event = Event::Resize(size.width, size.height);
        }
        let _ = self.inputs.try_send(Input::Event(CLIENT_ID, event));
    }

    pub async fn next(&mut self, app: &mut App, pause_input: bool) -> io::Result<TerminalEvent> {
        loop {
            if self.eof && self.inputs.capacity() == self.inputs.max_capacity() {
                return Ok(TerminalEvent::Closed);
            }
            tokio::select! {
                biased;
                Some(job) = self.jobs.recv(), if self.console.is_some() => {
                    drop(self.console.take());
                    let (cancel, cancelled) = oneshot::channel();
                    self.running = Some(Running {
                        cancel,
                        task: Box::pin(job.run(cancelled)),
                    });
                }
                () = async { self.running.as_mut().unwrap().task.as_mut().await },
                    if self.running.is_some() =>
                {
                    self.running = None;
                    self.console = Some(Console::open()?);
                    let size = area(Console::size()?.into());
                    let cell = Console::kitty_cell();
                    self.size = size;
                    self.cell = cell;
                    self.painter = Painter::new(cell);
                    self.keys = false;
                    let _ = self.inputs.try_send(Input::Cell(CLIENT_ID, cell));
                    let _ = self.inputs.try_send(Input::Event(
                        CLIENT_ID,
                        Event::Resize(size.width, size.height),
                    ));
                    return Ok(TerminalEvent::Redraw);
                }
                command = self.tui.next_command(app), if !pause_input => {
                    return Ok(match command {
                        Some(command) => TerminalEvent::Command(command),
                        None => TerminalEvent::Redraw,
                    });
                }
                result = async { self.console.as_mut().unwrap().1.next().await },
                    if self.console.is_some()
                        && !self.eof
                        && !pause_input
                        && self.inputs.capacity() >= 4 =>
                {
                    let Some(event) = result? else {
                        self.eof = true;
                        continue;
                    };
                    self.forward_event(event);
                }
            }
        }
    }

    pub async fn close(mut self) {
        if let Some(job) = self.running.take() {
            let _ = job.cancel.send(());
            job.task.await;
        }
        drop(self.console.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naive_runtime::config;

    #[test]
    fn area_clamps_degenerate_and_oversized_dimensions() {
        assert_eq!(area((0, 0)), Size::new(1, 1));
        assert_eq!(area((80, 24)), Size::new(80, 24));
        assert_eq!(area((4000, 2000)), Size::new(1000, 1000));
    }

    #[tokio::test]
    async fn direct_tui_and_painter_pipeline_renders_paste_resize_and_copy() {
        let (inputs, rx) = mpsc::channel(64);
        let mut tui = Tui::new(rx);
        let mut pictures = tui.pictures();
        pictures.mark_unchanged();
        let (clipboard, _clipboard) = mpsc::channel(1);
        let (close, _close) = oneshot::channel();
        let mut size = area((80, 24));
        let view = View {
            size,
            cell: None,
            directory: PathBuf::from("/"),
            notice: None,
            clipboard,
            close,
        };
        inputs.try_send(Input::Attach(CLIENT_ID, view)).unwrap();

        let config = config::Source::Bundled.load().unwrap();
        let mut runtime = config.runtime;
        let (mut app, picker) = App::restore(Default::default());
        app.keymap = config.keymap;
        app.panels = config.panels;
        runtime.update(&mut app, naive_client::Msg::Command(picker));

        assert!(tui.next_command(&mut app).await.is_none());
        assert!(tui.is_attached());
        tui.draw(&mut app, &mut runtime);

        let mut painter = Painter::new(None);
        for text in ["first", "second", "third"] {
            inputs
                .try_send(Input::Event(CLIENT_ID, Event::Paste(text.into())))
                .unwrap();
            let command = tui.next_command(&mut app).await.unwrap();
            runtime.update(&mut app, naive_client::Msg::Command(command));
            tui.draw(&mut app, &mut runtime);
            let picture = pictures.borrow_and_update().clone();
            let bytes = painter.paint(&picture, size).unwrap();
            assert!(String::from_utf8_lossy(&bytes).contains(text));
        }

        size = area((70, 20));
        inputs
            .try_send(Input::Event(
                CLIENT_ID,
                Event::Resize(size.width, size.height),
            ))
            .unwrap();
        assert!(tui.next_command(&mut app).await.is_none());
        tui.draw(&mut app, &mut runtime);
        let picture = pictures.borrow_and_update().clone();
        let bytes = painter.paint(&picture, size).unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("firstsecondthird"));
        assert_eq!(
            String::from_utf8(naive_tui::copy("copied 🍊")).unwrap(),
            "\x1b]52;c;Y29waWVkIPCfjYo=\x07"
        );
    }
}
