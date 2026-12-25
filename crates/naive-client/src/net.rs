//! Sockets opened by plugins. They report as messages, like processes.
use std::{fmt, path::PathBuf, time::Duration};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetAddress {
    Tcp(String, u16),
    Unix(PathBuf),
}

impl fmt::Display for NetAddress {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Tcp(host, port) if host.contains(':') => write!(f, "[{host}]:{port}"),
            Self::Tcp(host, port) => write!(f, "{host}:{port}"),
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

#[derive(Debug, PartialEq, Eq)]
pub enum NetRequest {
    Connect(u64, NetSpec),
    Listen(u64, NetSpec),
    /// An accepted connection reads nothing until its handlers exist.
    Read(u64),
    Write(u64, Vec<u8>),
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
    /// The other side sends nothing more. It may still read.
    Ended,
    /// Always the last event, with a reason unless it ended normally.
    Closed(Option<String>),
}
