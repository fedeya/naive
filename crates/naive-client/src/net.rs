//! Sockets and relays opened by plugins. They report as messages, like processes.
use std::{fmt, path::PathBuf, time::Duration};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetAddress {
    /// A host name or IP with a port.
    Inet(String, u16),
    Unix(PathBuf),
}

impl fmt::Display for NetAddress {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Inet(host, port) if host.contains(':') => write!(f, "[{host}]:{port}"),
            Self::Inet(host, port) => write!(f, "{host}:{port}"),
            Self::Unix(path) => write!(f, "{}", path.display()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetSpec {
    pub address: NetAddress,
    /// For the connection attempt. A listener ignores it.
    pub timeout: Duration,
    /// Encrypt a connection to a host and check its certificate.
    pub tls: bool,
    /// Keep a detached workspace running while this is open.
    pub keep_alive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpSpec {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, Vec<u8>)>,
    pub body: Option<Vec<u8>>,
    /// For the whole response, or only its start when streaming.
    pub timeout: Duration,
    pub redirect: bool,
    /// Report the body as it arrives instead of collecting it.
    pub stream: bool,
    /// The largest body to collect.
    pub max_bytes: usize,
    /// Keep a detached workspace running until the response ends.
    pub keep_alive: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HttpHead {
    pub status: u16,
    /// After any redirects.
    pub url: String,
    /// Lowercase names. Repeated headers are joined with commas.
    pub headers: Vec<(String, Vec<u8>)>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct HttpResult {
    /// Missing if there was no response.
    pub head: Option<HttpHead>,
    pub body: Vec<u8>,
    pub error: Option<String>,
}

/// A UDP socket has no connection. Each datagram names its peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdpSpec {
    pub host: String,
    pub port: u16,
    /// Allow sending to a broadcast address.
    pub broadcast: bool,
    pub keep_alive: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum NetRequest {
    Http(u64, HttpSpec),
    Connect(u64, NetSpec),
    Listen(u64, NetSpec),
    Bind(u64, UdpSpec),
    /// An accepted connection reads nothing until its handlers exist.
    Read(u64),
    Write(u64, Vec<u8>),
    /// One datagram from a UDP socket to a host and port.
    Send(u64, (String, u16), Vec<u8>),
    /// Send what is queued first. Cancels an HTTP request.
    Close(u64),
}

#[derive(Debug, PartialEq, Eq)]
pub enum NetEvent {
    /// Connected, or listening at this address.
    Opened(NetAddress),
    /// The ID of a new connection to this listener.
    Accepted(u64),
    Data(Vec<u8>),
    /// One whole datagram, with the IP and port that sent it.
    Datagram(Vec<u8>, String, u16),
    /// A datagram could not be sent or received. The socket stays open.
    Failed(String),
    /// The other side sends nothing more. It may still read.
    Ended,
    /// The start of a streamed HTTP response.
    Head(HttpHead),
    /// Always the last event of an HTTP request.
    Done(HttpResult),
    /// Always the last event of a socket, with a reason unless it ended normally.
    Closed(Option<String>),
    /// A relay forwarded one request.
    Relayed(RelayResult),
}

/// What a relay forwards and what it adds. Lua chooses all of it.
#[derive(Clone, PartialEq, Eq)]
pub struct RelaySpec {
    /// The only address that receives requests, unless `paths` is set.
    pub url: String,
    /// Also forward the path and query that the caller adds after the address
    /// of the relay. The path always stays below the one of `url`.
    pub paths: bool,
    /// Added on the last hop. The caller of the relay never sees them.
    pub headers: Vec<(String, String)>,
    /// Lowercase names of the headers that pass in both directions. A name
    /// that ends in `*` matches by prefix.
    pub forward: Vec<String>,
    pub methods: Vec<String>,
    /// Lowercase names of headers whose values the upstream issues. A request
    /// can only send a value that came back through this relay.
    pub claim: Vec<String>,
    /// The largest request body.
    pub max_bytes: usize,
    /// How long the upstream has to start its answer.
    pub timeout: Duration,
    /// Lowercase names of response headers whose values go into each result.
    pub report: Vec<String>,
    /// What the caller reads instead of the upstream's body, by status.
    pub replace: Vec<RelayAnswer>,
}

/// The body that a relay gives its caller when the upstream answers `status`.
#[derive(Clone, PartialEq, Eq)]
pub struct RelayAnswer {
    pub status: u16,
    pub content_type: String,
    pub body: String,
}

/// Where the caller reaches a relay and the credential that it has to send.
#[derive(Clone, PartialEq, Eq)]
pub struct RelayEntry {
    pub url: String,
    pub token: String,
}

/// The answer of the upstream, or why there was none. It never holds the
/// address or a query, and only the header values that its owner asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelayResult {
    /// Forwarding configuration generation when the request started.
    pub generation: u64,
    /// The caller disconnected before the upstream sent response headers.
    pub cancelled: bool,
    pub method: String,
    /// What the caller added to the path, for a relay that forwards paths.
    pub path: Option<String>,
    pub status: Option<u16>,
    pub error: Option<String>,
    /// The response headers named in `report` that the upstream sent.
    pub headers: Vec<(String, String)>,
    /// How many results of this relay were dropped since the one before.
    pub missed: u64,
}

/// The local HTTP relay of the host. A caller needs the address before it
/// returns, so these run at once instead of waiting in the request queue.
pub trait Relay {
    /// The relay ends with `session`, a one-based ID, for as long as it is open.
    fn open(&self, id: u64, spec: RelaySpec, session: Option<usize>) -> Result<RelayEntry, String>;
    /// Replace what an open relay forwards. Its address, credential and session
    /// stay. Another `url` forgets the values that the earlier one issued.
    /// Return the current generation, unchanged for identical settings.
    fn set(&self, id: u64, spec: RelaySpec) -> Result<u64, String>;
    fn close(&self, id: u64);
}
