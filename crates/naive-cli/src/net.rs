//! Run the sockets, HTTP requests and relays of plugins. The UI never waits for them.
mod http;
mod relay;
mod tls;
mod udp;

use std::{
    collections::HashMap,
    future::pending,
    io,
    path::PathBuf,
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use naive_client::{HttpResult, NetAddress, NetEvent, NetRequest, NetSpec};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream, UnixListener, UnixStream},
    sync::{mpsc, oneshot},
    time::{Duration, sleep, timeout},
};

/// The most data to queue for a connection that does not read it.
const LIMIT: usize = 16 << 20;
const CHUNK: usize = 64 << 10;
/// How long a closing connection has to take what is queued.
const GRACE: Duration = Duration::from_secs(5);
/// Lua counts its own sockets up from one. Accepted ones start here.
const ACCEPTED: u64 = 1 << 52;

trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

enum Report {
    Event(NetEvent),
    Accepted(Box<dyn Stream>),
}

type Reports = mpsc::Sender<(u64, Report)>;

/// Bytes to send. Only a datagram names where it goes.
type Outgoing = (Vec<u8>, Option<(String, u16)>);

enum Stop {
    /// Send what is queued first.
    Close,
    Fail(String),
}

struct Handle {
    keep_alive: bool,
    /// Dropping the sender ends the task at once.
    stop: Option<oneshot::Sender<Stop>>,
    read: Option<oneshot::Sender<()>>,
    input: Option<mpsc::UnboundedSender<Outgoing>>,
    queued: Arc<AtomicUsize>,
}

/// The other end of a connection handle.
struct Wires {
    stopped: oneshot::Receiver<Stop>,
    read: oneshot::Receiver<()>,
    writes: mpsc::UnboundedReceiver<Outgoing>,
    queued: Arc<AtomicUsize>,
}

fn wire(keep_alive: bool) -> (Handle, Wires) {
    let (stop, stopped) = oneshot::channel();
    let (start, read) = oneshot::channel();
    let (input, writes) = mpsc::unbounded_channel();
    let queued = Arc::new(AtomicUsize::new(0));
    let handle = Handle {
        keep_alive,
        stop: Some(stop),
        read: Some(start),
        input: Some(input),
        queued: queued.clone(),
    };
    let wires = Wires {
        stopped,
        read,
        writes,
        queued,
    };
    (handle, wires)
}

pub struct Net {
    live: HashMap<u64, Handle>,
    accepted: u64,
    relays: relay::Relays,
    http: http::Clients,
    reports: Reports,
    received: mpsc::Receiver<(u64, Report)>,
}

impl Net {
    pub fn new() -> Self {
        let (reports, received) = mpsc::channel(64);
        Self {
            live: HashMap::new(),
            accepted: ACCEPTED,
            relays: relay::Relays::new(reports.clone()),
            http: http::Clients::default(),
            reports,
            received,
        }
    }

    /// Lua opens relays through this, and the event loop ends them.
    pub fn relays(&self) -> relay::Relays {
        self.relays.clone()
    }

    pub fn keep_alive(&self) -> bool {
        self.live.values().any(|handle| handle.keep_alive)
    }

    pub fn apply(&mut self, request: NetRequest) {
        match request {
            NetRequest::Connect(id, spec) => {
                let (mut handle, mut wires) = wire(spec.keep_alive);
                // Its handlers already exist.
                let _ = handle.read.take().unwrap().send(());
                self.live.insert(id, handle);
                let reports = self.reports.clone();
                tokio::spawn(async move {
                    let attempt = async {
                        timeout(spec.timeout, connect(&spec))
                            .await
                            .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
                    };
                    let stream = tokio::select! {
                        stream = attempt => stream,
                        _ = &mut wires.stopped => return finish(id, None, &reports).await,
                    };
                    match stream {
                        Ok(stream) => {
                            let opened = Report::Event(NetEvent::Opened(spec.address));
                            let _ = reports.send((id, opened)).await;
                            serve(id, stream, wires, reports).await;
                        }
                        Err(error) => {
                            let reason = format!("{} · {error}", spec.address);
                            finish(id, Some(reason), &reports).await;
                        }
                    }
                });
            }
            NetRequest::Listen(id, spec) => {
                let (handle, wires) = wire(spec.keep_alive);
                self.live.insert(id, handle);
                let reports = self.reports.clone();
                tokio::spawn(async move {
                    let reason = tokio::select! {
                        result = listen(id, &spec.address, &reports) => result
                            .err()
                            .map(|error| format!("{} · {error}", spec.address)),
                        _ = wires.stopped => None,
                    };
                    finish(id, reason, &reports).await;
                });
            }
            NetRequest::Http(id, spec) => {
                let (handle, wires) = wire(spec.keep_alive);
                self.live.insert(id, handle);
                let client = self.http.get(spec.redirect);
                let reports = self.reports.clone();
                tokio::spawn(async move {
                    let result = tokio::select! {
                        result = http::run(id, client, spec, &reports) => result,
                        _ = wires.stopped => HttpResult {
                            error: Some("Cancelled".into()),
                            ..Default::default()
                        },
                    };
                    let done = Report::Event(NetEvent::Done(result));
                    let _ = reports.send((id, done)).await;
                });
            }
            NetRequest::Read(id) => {
                if let Some(read) = self.live.get_mut(&id).and_then(|h| h.read.take()) {
                    let _ = read.send(());
                }
            }
            NetRequest::Bind(id, spec) => {
                let (handle, wires) = wire(spec.keep_alive);
                self.live.insert(id, handle);
                let reports = self.reports.clone();
                tokio::spawn(async move {
                    let reason = udp::run(id, spec, wires, &reports).await;
                    finish(id, reason, &reports).await;
                });
            }
            NetRequest::Write(id, data) => self.queue(id, (data, None)),
            NetRequest::Send(id, peer, data) => self.queue(id, (data, Some(peer))),
            NetRequest::Close(id) => {
                if let Some(handle) = self.live.get_mut(&id) {
                    handle.input = None;
                    if let Some(stop) = handle.stop.take() {
                        let _ = stop.send(Stop::Close);
                    }
                }
            }
        }
    }

    fn queue(&mut self, id: u64, outgoing: Outgoing) {
        let Some(handle) = self.live.get_mut(&id) else {
            return;
        };
        let Some(input) = &handle.input else { return };
        let size = outgoing.0.len();
        if handle.queued.fetch_add(size, Ordering::Relaxed) + size > LIMIT {
            // Never block the UI or silently skip part of a protocol.
            handle.input = None;
            if let Some(stop) = handle.stop.take() {
                let _ = stop.send(Stop::Fail("Write queue full".into()));
            }
        } else {
            let _ = input.send(outgoing);
        }
    }

    pub async fn next(&mut self) -> (u64, NetEvent) {
        // This struct holds a sender, so the channel cannot close.
        let (id, report) = self.received.recv().await.unwrap();
        let event = match report {
            Report::Accepted(stream) => {
                let child = self.accepted;
                self.accepted += 1;
                let (handle, wires) = wire(false);
                self.live.insert(child, handle);
                tokio::spawn(serve(child, stream, wires, self.reports.clone()));
                NetEvent::Accepted(child)
            }
            Report::Event(event) => event,
        };
        if matches!(event, NetEvent::Closed(_) | NetEvent::Done(_)) {
            self.live.remove(&id);
        }
        (id, event)
    }
}

async fn finish(id: u64, reason: Option<String>, reports: &Reports) {
    let closed = Report::Event(NetEvent::Closed(reason));
    let _ = reports.send((id, closed)).await;
}

async fn connect(spec: &NetSpec) -> io::Result<Box<dyn Stream>> {
    Ok(match &spec.address {
        NetAddress::Inet(host, port) => {
            let stream = TcpStream::connect((host.as_str(), *port)).await?;
            stream.set_nodelay(true)?;
            if spec.tls {
                Box::new(tls::wrap(stream, host).await?)
            } else {
                Box::new(stream)
            }
        }
        NetAddress::Unix(path) => Box::new(UnixStream::connect(path).await?),
    })
}

/// A socket file outlives its process. Remove only the one created here.
struct SocketFile(PathBuf, (u64, u64));

impl Drop for SocketFile {
    fn drop(&mut self) {
        if identity(&self.0).is_ok_and(|current| current == self.1) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

fn identity(path: &std::path::Path) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path).map(|meta| (meta.dev(), meta.ino()))
}

async fn bind(path: &std::path::Path) -> io::Result<(UnixListener, SocketFile)> {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    let listener = match UnixListener::bind(path) {
        // A crash leaves the file behind, and nobody answers there.
        Err(error)
            if error.kind() == io::ErrorKind::AddrInUse
                && std::fs::symlink_metadata(path)?.file_type().is_socket()
                && UnixStream::connect(path)
                    .await
                    .is_err_and(|e| e.kind() == io::ErrorKind::ConnectionRefused) =>
        {
            std::fs::remove_file(path)?;
            UnixListener::bind(path)?
        }
        result => result?,
    };
    let file = SocketFile(path.to_owned(), identity(path)?);
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok((listener, file))
}

async fn listen(id: u64, address: &NetAddress, reports: &Reports) -> io::Result<()> {
    let opened = |address| reports.send((id, Report::Event(NetEvent::Opened(address))));
    match address {
        NetAddress::Inet(host, port) => {
            let listener = TcpListener::bind((host.as_str(), *port)).await?;
            let bound = listener.local_addr()?;
            let _ = opened(NetAddress::Inet(bound.ip().to_string(), bound.port())).await;
            loop {
                let stream = listener.accept().await.map(|(stream, _)| {
                    let _ = stream.set_nodelay(true);
                    Box::new(stream) as Box<dyn Stream>
                });
                accepted(id, stream, reports).await;
            }
        }
        NetAddress::Unix(path) => {
            let (listener, _file) = bind(path).await?;
            let _ = opened(address.clone()).await;
            loop {
                let stream = listener.accept().await;
                let stream = stream.map(|(stream, _)| Box::new(stream) as Box<dyn Stream>);
                accepted(id, stream, reports).await;
            }
        }
    }
}

async fn accepted(id: u64, stream: io::Result<Box<dyn Stream>>, reports: &Reports) {
    match stream {
        Ok(stream) => {
            let _ = reports.send((id, Report::Accepted(stream))).await;
        }
        // A client that left early or too many open files. Neither ends the
        // listener, but the second one would repeat at once.
        Err(_) => sleep(Duration::from_millis(100)).await,
    }
}

async fn serve(id: u64, stream: Box<dyn Stream>, wires: Wires, reports: Reports) {
    let reason = exchange(id, stream, wires, &reports).await;
    finish(id, reason, &reports).await;
}

/// Move data both ways until either side finishes. Returns why it failed.
async fn exchange(
    id: u64,
    stream: Box<dyn Stream>,
    wires: Wires,
    reports: &Reports,
) -> Option<String> {
    let Wires {
        mut stopped,
        read,
        mut writes,
        queued,
    } = wires;
    let (mut input, mut output) = tokio::io::split(stream);
    let mut read = pin!(async {
        // Without handlers the plugin closes the connection instead.
        if read.await.is_err() {
            return pending().await;
        }
        let mut buffer = Vec::new();
        loop {
            buffer.reserve(CHUNK);
            match input.read_buf(&mut buffer).await {
                Ok(0) => break,
                Ok(_) => {}
                // Many TLS servers drop the connection without saying goodbye.
                // Like other clients, take it as the end. Protocols that care
                // mark where their messages end.
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => break,
                Err(error) => return Err(error),
            }
            let data = Report::Event(NetEvent::Data(std::mem::take(&mut buffer)));
            let _ = reports.send((id, data)).await;
        }
        let _ = reports.send((id, Report::Event(NetEvent::Ended))).await;
        io::Result::Ok(())
    });
    let mut write = pin!(async {
        while let Some((data, _)) = writes.recv().await {
            output.write_all(&data).await?;
            queued.fetch_sub(data.len(), Ordering::Relaxed);
        }
        output.shutdown().await
    });
    let mut deadline = pin!(sleep(GRACE));
    let (mut reading, mut writing, mut closing) = (true, true, false);
    let mut failure = None;
    loop {
        tokio::select! {
            result = &mut read, if reading && !closing => {
                reading = false;
                if let Err(error) = result {
                    return Some(failure.unwrap_or_else(|| error.to_string()));
                }
                if !writing {
                    return failure;
                }
            }
            result = &mut write, if writing => {
                writing = false;
                match result {
                    Ok(()) => return None,
                    // The other side can reply and close before reading it all.
                    Err(error) if reading && !closing => {
                        failure = Some(error.to_string());
                        deadline.as_mut().reset(tokio::time::Instant::now() + GRACE);
                    }
                    Err(error) => return Some(error.to_string()),
                }
            }
            stop = &mut stopped, if !closing => match stop {
                Ok(Stop::Close) if writing => {
                    closing = true;
                    deadline.as_mut().reset(tokio::time::Instant::now() + GRACE);
                }
                Ok(Stop::Fail(reason)) => return Some(reason),
                Ok(Stop::Close) | Err(_) => return failure,
            },
            () = &mut deadline, if closing || failure.is_some() => {
                return failure.or_else(|| Some("Timed out while closing".into()));
            }
        }
    }
}

#[cfg(test)]
#[path = "net_tests.rs"]
mod tests;
