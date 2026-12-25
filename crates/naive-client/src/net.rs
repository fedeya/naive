//! Sockets opened by plugins. They report as messages, like processes.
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
    /// Keep a detached workspace running while this is open.
    pub keep_alive: bool,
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
    Connect(u64, NetSpec),
    Listen(u64, NetSpec),
    Bind(u64, UdpSpec),
    /// An accepted connection reads nothing until its handlers exist.
    Read(u64),
    Write(u64, Vec<u8>),
    /// One datagram from a UDP socket to a host and port.
    Send(u64, (String, u16), Vec<u8>),
    /// Send what is queued first.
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
    /// Always the last event, with a reason unless it ended normally.
    Closed(Option<String>),
}
