//! Connections of one running workspace. The UI loop never waits for a socket:
//! each connection follows the latest frame at its own pace.
use std::{env, fs, future::pending, io, path::PathBuf, sync::Arc, time::UNIX_EPOCH};

use naive_tui::{ClientId, Farewell, Input, Painter, Picture, Tui, View};
use ratatui::layout::Size;
use tokio::{
    io::{AsyncRead, AsyncWrite, DuplexStream, split},
    sync::{mpsc, oneshot, watch},
    task::JoinSet,
    time::{Duration, Instant, sleep_until, timeout},
};

use crate::protocol::{self, Control, Hello, Request};

/// A request to stop. Dropping it unanswered accepts it.
pub struct Stop {
    pub force: bool,
    pub refused: oneshot::Sender<String>,
}

/// Identify the executable, so rebuilding it while it runs does not go unnoticed.
pub fn build() -> String {
    let modified = env::current_exe()
        .and_then(fs::metadata)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default();
    format!("{}-{}", env!("CARGO_PKG_VERSION"), modified.as_millis())
}

#[derive(Clone)]
struct Shared {
    build: String,
    control: Option<PathBuf>,
    inputs: mpsc::Sender<Input>,
    stops: mpsc::Sender<Stop>,
    pictures: watch::Receiver<Arc<Picture>>,
}

/// How long a new server waits for its first terminal.
const GRACE: Duration = Duration::from_secs(10);

pub enum Listener {
    /// The terminal of this process. The workspace ends with it.
    Once(Option<DuplexStream>),
    #[cfg(unix)]
    Shared(crate::daemon::Lock),
}

enum Source {
    Once(Option<DuplexStream>),
    #[cfg(unix)]
    Shared(crate::daemon::Listener),
}

pub struct Connections {
    source: Source,
    grace: Option<Instant>,
    shared: Shared,
    stops: mpsc::Receiver<Stop>,
    tasks: JoinSet<()>,
    last_id: ClientId,
    pub hub: crate::workspace::Hub,
}

pub enum Incoming {
    Stop(Stop),
    Peer(Box<crate::workspace::Input>),
    Output(u64, naive_pty::PtyEvent),
    Accepted,
}
impl Connections {
    pub async fn next_input(&mut self) -> Incoming {
        #[cfg(unix)]
        if let Source::Shared(listener) = &self.source {
            tokio::select! {
                Some(input) = self.hub.rx.recv() => return Incoming::Peer(Box::new(input)),
                Some((id, event)) = self.hub.output.recv() => return Incoming::Output(id, event),
                (stream, remote) = listener.accept() => {
                    while self.tasks.try_join_next().is_some() {}
                    self.last_id += 1;
                    let id = self.last_id;
                    let tx = self.hub.tx.clone();
                    self.tasks.spawn(async move {
                        let _ = crate::workspace::wire::serve(stream, id, tx, remote).await;
                    });
                    return Incoming::Accepted
                }
                _ = sleep_until(self.grace.unwrap_or_else(Instant::now)), if self.grace.is_some() => return Incoming::Accepted
            }
        }
        self.next().await.map_or(Incoming::Accepted, Incoming::Stop)
    }

    pub fn open(listener: Listener, control: Option<PathBuf>) -> io::Result<(Self, Tui)> {
        let source = match listener {
            Listener::Once(stream) => Source::Once(stream),
            #[cfg(unix)]
            Listener::Shared(lock) => Source::Shared(lock.listen()?),
        };
        let (inputs, rx) = mpsc::channel(64);
        let (stops, stopped) = mpsc::channel(1);
        let tui = Tui::new(rx);
        let shared = Shared {
            build: build(),
            control,
            inputs,
            stops,
            pictures: tui.pictures(),
        };
        let connections = Self {
            source,
            grace: Some(Instant::now() + GRACE),
            shared,
            stops: stopped,
            tasks: JoinSet::new(),
            last_id: 0,
            hub: crate::workspace::Hub::new(),
        };
        Ok((connections, tui))
    }

    pub fn shared(&self) -> bool {
        !matches!(self.source, Source::Once(_))
    }

    /// Whether to exit after the last terminal left. A shared workspace also
    /// waits for its agents and programs. Starting again loads the current
    /// configuration and executable.
    pub fn finished(&mut self, attached: bool, idle: bool) -> bool {
        if attached || self.grace.is_some_and(|until| until <= Instant::now()) {
            self.grace = None;
        }
        !attached && self.grace.is_none() && (idle || !self.shared())
    }

    /// Serve the next terminal or return a request to stop. None means that it
    /// may be time to check `finished`.
    pub async fn next(&mut self) -> Option<Stop> {
        if let Source::Once(stream) = &mut self.source
            && let Some(stream) = stream.take()
        {
            self.serve(stream);
            return None;
        }
        tokio::select! {
            stop=self.stops.recv()=>stop,
            _=sleep_until(self.grace.unwrap_or_else(Instant::now)), if self.grace.is_some()=>None,
            _=pending::<()>()=>None,
        }
    }

    fn serve(&mut self, stream: impl AsyncRead + AsyncWrite + Send + 'static) {
        while self.tasks.try_join_next().is_some() {}
        self.last_id += 1;
        let (id, shared) = (self.last_id, self.shared.clone());
        self.tasks.spawn(async move {
            let _ = shared.serve(id, stream).await;
        });
    }

    /// Let everyone read the farewell after the TUI is dropped.
    pub async fn close(mut self) {
        self.hub.close();
        self.source = Source::Once(None);
        let _ = timeout(Duration::from_secs(1), async {
            while self.tasks.join_next().await.is_some() {}
        })
        .await;
    }
}

impl Shared {
    async fn serve(self, id: ClientId, stream: impl AsyncRead + AsyncWrite) -> io::Result<()> {
        let (mut input, mut out) = split(stream);
        let hello = match timeout(Duration::from_secs(5), protocol::request(&mut input)).await? {
            Ok(Some(Request::Attach(hello))) if hello.version == protocol::VERSION => hello,
            Ok(Some(Request::Stop { force })) => {
                let (refused, reason) = oneshot::channel();
                if self.stops.send(Stop { force, refused }).await.is_err() {
                    return Ok(());
                }
                let answer = match reason.await {
                    Ok(reason) => Control::Refused(reason),
                    Err(_) => Control::Bye(String::new()),
                };
                return protocol::control(&mut out, &answer).await;
            }
            Ok(None) => return Ok(()),
            _ => {
                let reason =
                    "A different version of Naive is running. Run `naive stop` and try again";
                return protocol::control(&mut out, &Control::Refused(reason.into())).await;
            }
        };
        if hello.inside.is_some() && hello.inside == self.control {
            let reason = "This terminal is already inside Naive";
            return protocol::control(&mut out, &Control::Refused(reason.into())).await;
        }

        let Hello {
            build,
            size,
            directory,
            kitty_cell,
            ..
        } = hello;
        let (close, closed) = oneshot::channel();
        let (clipboard, copied) = mpsc::channel(8);
        let (resized, terminal) = watch::channel((area(size), kitty_cell));
        let mut pictures = self.pictures.clone();
        pictures.mark_unchanged();
        let view = View {
            size: terminal.borrow().0,
            cell: kitty_cell,
            directory,
            notice: (build != self.build).then(|| {
                "Naive was rebuilt · `naive stop` ends the older one still running".into()
            }),
            clipboard,
            close,
        };
        if self.inputs.send(Input::Attach(id, view)).await.is_err() {
            return Ok(());
        }
        let result = tokio::select! {
            result = self.read(id, &mut input, resized) => result,
            result = write(&mut out, pictures, terminal, (copied, closed)) => result,
        };
        let _ = self.inputs.send(Input::Detach(id)).await;
        result
    }

    async fn read(
        &self,
        id: ClientId,
        input: &mut (impl AsyncRead + Unpin),
        resized: watch::Sender<Terminal>,
    ) -> io::Result<()> {
        use crossterm::event::Event;
        while let Some(request) = protocol::request(input).await? {
            let mut event = match request {
                Request::Event(event) => event,
                Request::Cell(cell) => {
                    resized.send_modify(|terminal| terminal.1 = cell);
                    if self.inputs.send(Input::Cell(id, cell)).await.is_err() {
                        break;
                    }
                    continue;
                }
                _ => return Err(io::Error::from(io::ErrorKind::InvalidData)),
            };
            if let Event::Resize(width, height) = event {
                let size = area((width, height));
                event = Event::Resize(size.width, size.height);
                resized.send_modify(|terminal| terminal.0 = size);
            }
            if self.inputs.send(Input::Event(id, event)).await.is_err() {
                break;
            }
        }
        Ok(())
    }
}

/// The grid of a terminal and its pixels per cell, if it draws images.
type Terminal = (Size, Option<(u16, u16)>);

/// A terminal can report no size at all while it opens.
fn area((width, height): (u16, u16)) -> Size {
    Size::new(width.clamp(1, 1000), height.clamp(1, 1000))
}

async fn write(
    out: &mut (impl AsyncWrite + Unpin),
    mut pictures: watch::Receiver<Arc<Picture>>,
    mut terminal: watch::Receiver<Terminal>,
    (mut copied, mut closed): (mpsc::Receiver<String>, oneshot::Receiver<Farewell>),
) -> io::Result<()> {
    let mut painter = Painter::new(terminal.borrow().1);
    let mut keys = false;
    let mut started = false;
    loop {
        tokio::select! {
            biased;
            farewell = &mut closed => {
                let message = match farewell {
                    Ok(Farewell::Restart(path, data)) => Control::Restart(path, data),
                    Ok(Farewell::Bye(text)) => Control::Bye(text),
                    Err(_) => Control::Bye("Naive stopped".into()),
                };
                return protocol::control(out, &message).await;
            }
            Some(text) = copied.recv() => {
                protocol::paint(out, &naive_tui::copy(&text)).await?;
                continue;
            }
            Ok(()) = pictures.changed() => started = true,
            Ok(()) = terminal.changed(), if started => {
                painter = Painter::new(terminal.borrow().1);
                keys = false;
            }
        }
        let picture = pictures.borrow_and_update().clone();
        let (size, cell) = *terminal.borrow_and_update();
        painter.set_cell(cell);
        let terminal_keys = picture.terminal_keys;
        let bytes = if cell.is_some() && picture.has_embedded_images() {
            let (next, result) = tokio::task::spawn_blocking(move || {
                let result = painter.paint(&picture, size);
                (painter, result)
            })
            .await
            .map_err(io::Error::other)?;
            painter = next;
            result?
        } else {
            painter.paint(&picture, size)?
        };
        if !bytes.is_empty() {
            protocol::paint(out, &bytes).await?;
        }
        if keys != terminal_keys {
            keys = terminal_keys;
            protocol::control(out, &Control::TerminalKeys(keys)).await?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Reply;
    use crossterm::event::Event;
    use naive_client::App;
    use naive_runtime::config;

    fn hello(size: (u16, u16)) -> Hello {
        Hello {
            version: protocol::VERSION,
            build: build(),
            size,
            directory: "/".into(),
            kitty_cell: None,
            inside: None,
        }
    }

    async fn attach(connections: &mut Connections, hello: Hello) -> DuplexStream {
        let (server, mut client) = tokio::io::duplex(256);
        connections.serve(server);
        protocol::send(&mut client, &Request::Attach(hello))
            .await
            .unwrap();
        client
    }

    async fn until(client: &mut DuplexStream, text: &str) {
        loop {
            match protocol::reply(client).await.unwrap().unwrap() {
                Reply::Paint(bytes) if String::from_utf8_lossy(&bytes).contains(text) => return,
                Reply::Paint(_) => {}
                other => panic!("{other:?}"),
            }
        }
    }

    async fn control(client: &mut DuplexStream) -> Control {
        loop {
            if let Reply::Control(control) = protocol::reply(client).await.unwrap().unwrap() {
                return control;
            }
        }
    }

    #[tokio::test]
    async fn a_stalled_terminal_does_not_hold_back_the_others() {
        let control_socket = PathBuf::from("/control");
        let (mut connections, mut tui) =
            Connections::open(Listener::Once(None), Some(control_socket.clone())).unwrap();
        assert!(!connections.finished(false, true));

        let mut stalled = attach(&mut connections, hello((60, 20))).await;
        let mut active = attach(&mut connections, hello((80, 24))).await;
        let mut nested = hello((80, 24));
        nested.inside = Some(control_socket);
        let mut nested = attach(&mut connections, nested).await;
        let mut old = hello((80, 24));
        old.version += 1;
        let mut old = attach(&mut connections, old).await;

        let config = config::Source::Bundled.load().unwrap();
        let mut runtime = config.runtime;
        let (mut app, picker) = App::restore(Default::default());
        app.keymap = config.keymap;
        app.panels = config.panels;
        runtime.update(&mut app, naive_client::Msg::Command(picker));
        let client = async {
            for client in [&mut nested, &mut old] {
                assert!(matches!(control(client).await, Control::Refused(_)));
            }
            for text in ["first", "second", "third"] {
                let paste = Request::Event(Event::Paste(text.into()));
                protocol::send(&mut active, &paste).await.unwrap();
                until(&mut active, text).await;
            }
            until(&mut stalled, "third").await;
            drop(stalled);
            protocol::send(&mut active, &Request::Event(Event::Resize(70, 20)))
                .await
                .unwrap();
            until(&mut active, "firstsecondthird").await;
            let paste = Request::Event(Event::Paste("copy".into()));
            protocol::send(&mut active, &paste).await.unwrap();
            until(&mut active, "\x1b]52;c;Y29waWVkIPCfjYo=\x07").await;
        };
        let host = async {
            loop {
                tokio::select! {
                    command = tui.next_command(&mut app) => if let Some(command) = command {
                        if app.float().is_some_and(|f| f.text.ends_with("third")) {
                            tui.copy("copied 🍊".into()).unwrap();
                        }
                        runtime.update(&mut app, naive_client::Msg::Command(command));
                    },
                    _ = connections.next() => {}
                }
                tui.draw(&mut app, &mut runtime);
            }
        };
        timeout(Duration::from_secs(10), async {
            tokio::select! { _ = client => {}, () = host => {} }
        })
        .await
        .unwrap();

        assert!(tui.is_attached());
        tui.detach("See you".into());
        assert_eq!(control(&mut active).await, Control::Bye("See you".into()));
        drop(tui);
        connections.close().await;
    }
}
