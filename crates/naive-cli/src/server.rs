//! Connections of one running workspace. The UI loop never waits for a socket:
//! each connection follows the latest frame at its own pace.
use std::{
    env, fs,
    future::pending,
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::UNIX_EPOCH,
};

use naive_client::ProcessResult;
use naive_tui::{ClientId, Errand, Farewell, Input, Painter, Picture, Tui, View};
use ratatui::layout::Size;
use tokio::{
    io::{AsyncRead, AsyncWrite, DuplexStream, split},
    sync::{mpsc, oneshot, watch},
    task::JoinSet,
    time::{Duration, Instant, sleep_until, timeout},
};

use crate::protocol::{self, Control, Ended, Hello, Program, Request};

/// A request to stop. Dropping it unanswered accepts it.
pub struct Stop {
    pub force: bool,
    pub refused: oneshot::Sender<String>,
}

/// What a terminal asks of the workspace besides input.
pub enum Report {
    Stop(Stop),
    /// A program that borrowed a terminal ended.
    Returned(u64, ProcessResult),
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
    reports: mpsc::Sender<Report>,
    pictures: watch::Receiver<Arc<Picture>>,
}

/// How long a new server waits for its first terminal.
const GRACE: Duration = Duration::from_secs(10);

enum Stream {
    Local(DuplexStream),
    #[cfg(unix)]
    Socket(tokio::net::UnixStream),
}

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
    // The client that started the server is about to connect.
    grace: Option<Instant>,
    shared: Shared,
    reports: mpsc::Receiver<Report>,
    tasks: JoinSet<()>,
    last_id: ClientId,
}

impl Connections {
    pub fn open(listener: Listener, control: Option<PathBuf>) -> io::Result<(Self, Tui)> {
        // Listen last, so a client that connects finds a working server.
        let source = match listener {
            Listener::Once(stream) => Source::Once(stream),
            #[cfg(unix)]
            Listener::Shared(lock) => Source::Shared(lock.listen()?),
        };
        let (inputs, rx) = mpsc::channel(64);
        let (reports, received) = mpsc::channel(8);
        let tui = Tui::new(rx);
        let shared = Shared {
            build: build(),
            control,
            inputs,
            reports,
            pictures: tui.pictures(),
        };
        let connections = Self {
            source,
            grace: Some(Instant::now() + GRACE),
            shared,
            reports: received,
            tasks: JoinSet::new(),
            last_id: 0,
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

    /// Serve the next terminal or return what one of them reports. None means that it
    /// may be time to check `finished`.
    pub async fn next(&mut self) -> Option<Report> {
        let next = async {
            match &mut self.source {
                Source::Once(stream) => match stream.take() {
                    Some(stream) => Stream::Local(stream),
                    None => pending().await,
                },
                #[cfg(unix)]
                Source::Shared(listener) => Stream::Socket(listener.accept().await),
            }
        };
        let stream = tokio::select! {
            stream = next => stream,
            Some(report) = self.reports.recv() => return Some(report),
            _ = sleep_until(self.grace.unwrap_or_else(Instant::now)), if self.grace.is_some() => return None,
        };
        match stream {
            Stream::Local(stream) => self.serve(stream),
            #[cfg(unix)]
            Stream::Socket(stream) => self.serve(stream),
        }
        None
    }

    fn serve(&mut self, stream: impl AsyncRead + AsyncWrite + Send + 'static) {
        while self.tasks.try_join_next().is_some() {}
        self.last_id += 1;
        let (id, shared) = (self.last_id, self.shared.clone());
        self.tasks.spawn(async move {
            // An error means that this terminal is gone. The workspace continues.
            let _ = shared.serve(id, stream).await;
        });
    }

    /// Let everyone read the farewell after the TUI is dropped.
    pub async fn close(mut self) {
        // New clients start another server, which waits for this one to finish.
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
                let stop = Report::Stop(Stop { force, refused });
                if self.reports.send(stop).await.is_err() {
                    return Ok(());
                }
                let answer = match reason.await {
                    Ok(reason) => Control::Refused(reason),
                    Err(_) => Control::Bye(String::new()),
                };
                return protocol::control(&mut out, &answer).await;
            }
            Ok(None) => return Ok(()),
            Ok(Some(Request::Attach(hello))) if hello.remote => {
                let reason = "Each computer runs a different version of Naive. Update both and restart Naive there";
                return protocol::control(&mut out, &Control::Refused(reason.into())).await;
            }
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
            remote,
            ..
        } = hello;
        let (close, closed) = oneshot::channel();
        let (errands, errand) = mpsc::channel(8);
        let lent = Lent::default();
        let (returned, back) = mpsc::channel(1);
        let (resized, terminal) = watch::channel((area(size), kitty_cell));
        let mut pictures = self.pictures.clone();
        // Whatever was drawn before now may belong to another layout.
        pictures.mark_unchanged();
        let view = View {
            size: terminal.borrow().0,
            cell: kitty_cell,
            // The path belongs to the other computer.
            directory: if remote {
                env::home_dir().unwrap_or_else(|| "/".into())
            } else {
                directory
            },
            remote,
            notice: (!remote && build != self.build).then(|| {
                "Naive was rebuilt · `naive stop` ends the older one still running".into()
            }),
            errands,
            close,
        };
        if self.inputs.send(Input::Attach(id, view)).await.is_err() {
            return Ok(());
        }
        let result = tokio::select! {
            result = self.read(id, &mut input, resized, (&lent, returned)) => result,
            result = write(&mut out, pictures, terminal, (errand, closed), (&lent, back)) => result,
        };
        if remote {
            // Closing ends the program that carries the farewell, so wait until
            // the other computer has read it and hung up.
            let mut rest = tokio::io::sink();
            let left = tokio::io::copy(&mut input, &mut rest);
            let _ = timeout(Duration::from_secs(1), left).await;
        }
        let programs = std::mem::take(&mut *lent.lock().unwrap());
        for program in programs {
            let result = ProcessResult {
                error: Some("The terminal closed".into()),
                ..Default::default()
            };
            let _ = self.reports.send(Report::Returned(program, result)).await;
        }
        let _ = self.inputs.send(Input::Detach(id)).await;
        result
    }

    async fn read(
        &self,
        id: ClientId,
        input: &mut (impl AsyncRead + Unpin),
        resized: watch::Sender<Terminal>,
        (lent, returned): (&Lent, mpsc::Sender<()>),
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
                Request::Returned(Ended {
                    id,
                    code,
                    signal,
                    error,
                }) => {
                    let known = {
                        let mut lent = lent.lock().unwrap();
                        let index = lent.iter().position(|program| *program == id);
                        index.map(|index| lent.remove(index))
                    };
                    if known.is_none() {
                        return Err(io::Error::from(io::ErrorKind::InvalidData));
                    }
                    let result = ProcessResult {
                        code,
                        signal,
                        error,
                        ..Default::default()
                    };
                    let _ = returned.send(()).await;
                    let report = Report::Returned(id, result);
                    if self.reports.send(report).await.is_err() {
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

/// Programs that have this terminal now.
type Lent = Mutex<Vec<u64>>;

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
    (mut errands, mut closed): (mpsc::Receiver<Errand>, oneshot::Receiver<Farewell>),
    (lent, mut returned): (&Lent, mpsc::Receiver<()>),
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
            Some(errand) = errands.recv() => {
                match errand {
                    Errand::Copy(text) => protocol::paint(out, &naive_tui::copy(&text)).await?,
                    Errand::Run(id, spec) => {
                        lent.lock().unwrap().push(id);
                        let program = Program {
                            command: spec.argv,
                            env: spec.env,
                            cwd: spec.cwd.unwrap_or_else(|| ".".into()),
                        };
                        protocol::control(out, &Control::Lend(id, program)).await?;
                    }
                }
                continue;
            }
            Some(()) = returned.recv() => {
                // The program left its own screen behind.
                painter = Painter::new(terminal.borrow().1);
                keys = false;
                protocol::control(out, &Control::Resumed).await?;
                if !started {
                    continue;
                }
            }
            Ok(()) = pictures.changed() => started = true,
            Ok(()) = terminal.changed(), if started => {}
        }
        let picture = pictures.borrow_and_update().clone();
        let (size, cell) = *terminal.borrow_and_update();
        painter.set_cell(cell);
        let bytes = painter.paint(&picture, size)?;
        if !bytes.is_empty() {
            protocol::paint(out, &bytes).await?;
        }
        if keys != picture.terminal_keys {
            keys = picture.terminal_keys;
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
            remote: false,
        }
    }

    async fn attach(connections: &mut Connections, hello: Hello) -> DuplexStream {
        // Smaller than a frame, so an idle reader blocks its connection.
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
        assert!(!connections.finished(false, true)); // The first terminal is on its way.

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
            // The host copies in response to this paste.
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

    #[tokio::test]
    async fn closing_waits_until_another_computer_hangs_up() {
        let (mut connections, mut tui) = Connections::open(Listener::Once(None), None).unwrap();
        let mut far = hello((80, 24));
        far.remote = true;
        let mut far = attach(&mut connections, far).await;
        let mut app = App::default();
        while !tui.is_attached() {
            tui.next_command(&mut app).await;
        }
        tui.detach("See you".into());
        assert_eq!(control(&mut far).await, Control::Bye("See you".into()));
        drop(tui);
        let moment = Duration::from_millis(200);
        let mut close = std::pin::pin!(connections.close());
        assert!(timeout(moment, &mut close).await.is_err());
        drop(far);
        timeout(moment, close).await.unwrap();
    }
}
