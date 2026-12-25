//! Frames between the workspace and an attached terminal. A frame has a kind,
//! a length and a payload. Painted bytes travel as they are, the rest as JSON.
use std::{io, path::PathBuf};

use crossterm::event::Event;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Increase this after any change to the messages below.
pub const VERSION: u32 = 5;
// Large enough for any paste or frame, small enough to reject garbage.
const LIMIT: u32 = 64 << 20;
const JSON: u8 = 0;
const PAINT: u8 = 1;

#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    Attach(Hello),
    Event(Event),
    /// Pixels per cell after the font may have changed.
    Cell(Option<(u16, u16)>),
    /// The terminal is back from a program.
    Returned(Ended),
    // Other versions must still understand this one.
    Stop {
        force: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hello {
    pub version: u32,
    pub build: String,
    pub size: (u16, u16),
    #[serde(default)]
    pub kitty_cell: Option<(u16, u16)>,
    pub directory: PathBuf,
    /// The control socket inherited when this terminal runs inside Naive.
    pub inside: Option<PathBuf>,
    /// On another computer, where local paths and programs mean nothing.
    #[serde(default)]
    pub remote: bool,
}

/// Something to run in the terminal instead of the workspace.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    pub command: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Ended {
    pub id: u64,
    pub code: Option<i32>,
    pub signal: Option<i32>,
    /// Why it could not run.
    pub error: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    Paint(Vec<u8>),
    Control(Control),
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Control {
    TerminalKeys(bool),
    /// Step aside for this program. Clients of another computer ignore it.
    Lend(u64, Program),
    /// The next frame starts from an empty screen.
    Resumed,
    /// The request cannot be granted.
    Refused(String),
    /// The connection ends normally.
    Bye(String),
    /// Only clients launched from this same path should reattach.
    Restart(PathBuf, Option<String>),
}

async fn write(out: &mut (impl AsyncWrite + Unpin), kind: u8, payload: &[u8]) -> io::Result<()> {
    let len = u32::try_from(payload.len()).map_err(io::Error::other)?;
    let mut frame = Vec::with_capacity(payload.len() + 5);
    frame.push(kind);
    frame.extend_from_slice(&len.to_be_bytes());
    frame.extend_from_slice(payload);
    out.write_all(&frame).await?;
    out.flush().await
}

/// Return None at a clean end of stream. Dropping this future can lose part of a frame.
async fn read(input: &mut (impl AsyncRead + Unpin)) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut kind = [0];
    if input.read(&mut kind).await? == 0 {
        return Ok(None);
    }
    let len = input.read_u32().await?;
    if len > LIMIT {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    let mut payload = Vec::new();
    // Grow with the data instead of trusting the announced length.
    input.take(len.into()).read_to_end(&mut payload).await?;
    if payload.len() != len as usize {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
    }
    Ok(Some((kind[0], payload)))
}

fn parse<T: DeserializeOwned>(payload: &[u8]) -> io::Result<T> {
    serde_json::from_slice(payload).map_err(io::Error::from)
}

pub async fn send(out: &mut (impl AsyncWrite + Unpin), request: &Request) -> io::Result<()> {
    write(out, JSON, &serde_json::to_vec(request)?).await
}

pub async fn request(input: &mut (impl AsyncRead + Unpin)) -> io::Result<Option<Request>> {
    match read(input).await? {
        Some((JSON, payload)) => parse(&payload).map(Some),
        Some(_) => Err(io::Error::from(io::ErrorKind::InvalidData)),
        None => Ok(None),
    }
}

pub async fn paint(out: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> io::Result<()> {
    write(out, PAINT, bytes).await
}

pub async fn control(out: &mut (impl AsyncWrite + Unpin), control: &Control) -> io::Result<()> {
    write(out, JSON, &serde_json::to_vec(control)?).await
}

pub async fn reply(input: &mut (impl AsyncRead + Unpin)) -> io::Result<Option<Reply>> {
    match read(input).await? {
        Some((PAINT, payload)) => Ok(Some(Reply::Paint(payload))),
        Some((JSON, payload)) => parse(&payload).map(|c| Some(Reply::Control(c))),
        Some(_) => Err(io::Error::from(io::ErrorKind::InvalidData)),
        None => Ok(None),
    }
}
