use super::*;
use naive_client::Change;
use naive_protocol::{TerminalSnapshot, frame};
use serde::de::DeserializeOwned;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub async fn read<T: DeserializeOwned>(input: &mut (impl AsyncRead + Unpin)) -> io::Result<T> {
    let len = input.read_u32().await?;
    frame::payload(&mut &[][..], len)?;
    let mut bytes = vec![0; len as usize + 4];
    bytes[..4].copy_from_slice(&len.to_be_bytes());
    input.read_exact(&mut bytes[4..]).await?;
    frame::decode(&mut bytes.as_slice())?.ok_or(io::ErrorKind::UnexpectedEof.into())
}
pub async fn payload(input: &mut (impl AsyncRead + Unpin), len: u32) -> io::Result<Vec<u8>> {
    frame::payload(&mut &[][..], len)?;
    let mut data = vec![0; len as usize];
    input.read_exact(&mut data).await?;
    Ok(data)
}
pub fn encode(value: &impl serde::Serialize, data: &[u8]) -> io::Result<Vec<u8>> {
    let mut buf = frame::encode(value)?;
    buf.extend(data);
    Ok(buf)
}
pub async fn write(
    mut output: impl AsyncWrite + Unpin,
    mut rx: mpsc::UnboundedReceiver<Vec<u8>>,
) -> io::Result<()> {
    while let Some(data) = rx.recv().await {
        output.write_all(&data).await?;
    }
    Ok(())
}

#[derive(Default)]
struct Queue {
    frames: VecDeque<Frame>,
    controls: usize,
    sessions: HashMap<Uuid, usize>,
    bytes: HashMap<u64, usize>,
}

enum Frame {
    Control(Vec<u8>),
    Session(Uuid, Vec<u8>),
    Delta(Uuid, RunId, String, String),
    Pty(u64, Vec<u8>),
    Reset(u64, Vec<u8>),
}

impl Frame {
    fn session(&self) -> Option<Uuid> {
        match self {
            Self::Session(uuid, _) | Self::Delta(uuid, ..) => Some(*uuid),
            _ => None,
        }
    }
}

pub struct Outbox {
    queue: Arc<Mutex<Queue>>,
    wake: mpsc::Sender<()>,
}

impl Outbox {
    pub(super) fn new() -> (Self, mpsc::Receiver<()>) {
        let (wake, rx) = mpsc::channel(1);
        (
            Self {
                queue: Default::default(),
                wake,
            },
            rx,
        )
    }
    #[cfg(test)]
    pub(super) fn events(&self) -> Vec<E> {
        let mut queue = self.queue.lock().unwrap();
        std::iter::from_fn(|| queue.pop())
            .filter_map(|frame| match frame {
                Frame::Control(bytes) | Frame::Session(_, bytes) => {
                    Some(frame::decode(&mut bytes.as_slice()).unwrap().unwrap())
                }
                _ => None,
            })
            .collect()
    }
    fn notify(&self) -> io::Result<()> {
        match self.wake.try_send(()) {
            Err(mpsc::error::TrySendError::Closed(_)) => Err(io::ErrorKind::BrokenPipe.into()),
            _ => Ok(()),
        }
    }
    pub fn send(&self, event: &E, data: &[u8]) -> io::Result<()> {
        let mut queue = self.queue.lock().unwrap();
        if queue.controls >= 256 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        queue.controls += 1;
        queue.frames.push_back(Frame::Control(encode(event, data)?));
        self.notify()
    }
    pub fn session(&self, uuid: Uuid, event: &E) -> io::Result<bool> {
        let mut queue = self.queue.lock().unwrap();
        let frame = if let E::AgentEvent(
            uuid,
            AgentEvent::Turn {
                run,
                change: Change::Delta { item, text },
                joined_uuid: None,
                native_turn_id: None,
                duration_ms: None,
            },
        ) = event
        {
            if let Some(Frame::Delta(u, r, i, t)) = queue.frames.back_mut()
                && u == uuid
                && r == run
                && i == item
                && t.len() + text.len() <= 1 << 20
            {
                t.push_str(text);
                return Ok(false);
            }
            Frame::Delta(*uuid, *run, item.clone(), text.clone())
        } else {
            Frame::Session(uuid, encode(event, &[])?)
        };
        let count = queue.sessions.entry(uuid).or_default();
        if *count >= 256 {
            queue.frames.retain(|f| f.session() != Some(uuid));
            queue.sessions.remove(&uuid);
            return Ok(true);
        }
        *count += 1;
        queue.frames.push_back(frame);
        self.notify()?;
        Ok(false)
    }
    pub fn pty(
        &self,
        id: u64,
        event: &E,
        data: &[u8],
        reset: impl FnOnce() -> io::Result<(TerminalSnapshot, Vec<u8>)>,
    ) -> io::Result<Option<u64>> {
        let mut bytes = encode(event, data)?;
        let mut queue = self.queue.lock().unwrap();
        let mut next = None;
        if queue.bytes.get(&id).copied().unwrap_or_default() + bytes.len() > 2 << 20 {
            queue
                .frames
                .retain(|f| !matches!(f, Frame::Pty(key, _) | Frame::Reset(key, _) if *key == id));
            queue.bytes.remove(&id);
            let (snapshot, data) = reset()?;
            next = Some(snapshot.next_seq);
            bytes = encode(&E::TerminalReset(snapshot), &data)?;
            queue.frames.push_back(Frame::Reset(id, bytes));
        } else {
            *queue.bytes.entry(id).or_default() += bytes.len();
            queue.frames.push_back(Frame::Pty(id, bytes));
        }
        self.notify()?;
        Ok(next)
    }
}

impl Queue {
    fn pop(&mut self) -> Option<Frame> {
        let frame = self.frames.pop_front()?;
        if let Frame::Pty(id, bytes) = &frame {
            let count = self.bytes.get_mut(id).unwrap();
            *count -= bytes.len();
            if *count == 0 {
                self.bytes.remove(id);
            }
        } else if let Some(uuid) = frame.session() {
            let count = self.sessions.get_mut(&uuid).unwrap();
            *count -= 1;
            if *count == 0 {
                self.sessions.remove(&uuid);
            }
        } else if !matches!(frame, Frame::Reset(..)) {
            self.controls -= 1;
        }
        Some(frame)
    }
}

async fn drain(
    mut output: impl AsyncWrite + Unpin,
    queue: Arc<Mutex<Queue>>,
    mut rx: mpsc::Receiver<()>,
) -> io::Result<()> {
    while rx.recv().await.is_some() {
        loop {
            let frame = queue.lock().unwrap().pop();
            let bytes = match frame {
                Some(
                    Frame::Control(bytes)
                    | Frame::Session(_, bytes)
                    | Frame::Pty(_, bytes)
                    | Frame::Reset(_, bytes),
                ) => bytes,
                Some(Frame::Delta(uuid, run, item, text)) => encode(
                    &E::AgentEvent(uuid, AgentEvent::turn(run, Change::Delta { item, text })),
                    &[],
                )?,
                None => break,
            };
            output.write_all(&bytes).await?;
        }
    }
    Ok(())
}

pub async fn serve(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    peer: u64,
    tx: mpsc::Sender<Input>,
    remote: bool,
) -> io::Result<()> {
    let (mut input, mut output) = tokio::io::split(stream);
    let ClientFrame::Request { id, request } =
        tokio::time::timeout(std::time::Duration::from_secs(5), read(&mut input)).await??
    else {
        return Ok(());
    };
    let (out, rx) = Outbox::new();
    let queue = out.queue.clone();
    let send = |event| async { tx.send(event).await.map_err(|_| io::ErrorKind::BrokenPipe) };
    match request {
        C::Hello(version) if naive_protocol::compatible(version) => {
            send(Input::Join(peer, id, out, remote)).await?
        }
        C::Stop { force } if !remote => {
            send(Input::Stop(id, force, out)).await?;
            return drain(output, queue, rx).await;
        }
        _ => {
            return output
                .write_all(&encode(
                    &E::Reply {
                        id,
                        result: Err(if remote && !matches!(request, C::Hello(_)) {
                            "Local workspace control is unavailable remotely"
                        } else {
                            "Incompatible Naive workspace"
                        }
                        .into()),
                    },
                    &[],
                )?)
                .await;
        }
    }
    let receive = async {
        loop {
            let frame = read(&mut input).await?;
            let data = match &frame {
                ClientFrame::Request {
                    request: C::TerminalInput { len, .. },
                    ..
                } => payload(&mut input, *len).await?,
                _ => vec![],
            };
            if send(Input::Frame(peer, frame, data)).await.is_err() {
                break Ok::<(), io::Error>(());
            }
        }
    };
    let result = tokio::select! {r=receive=>r,r=drain(output,queue,rx)=>r};
    let _ = send(Input::Left(peer)).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_discards_only_the_stalled_subscription() {
        let (out, _rx) = Outbox::new();
        let a = Uuid::now_v7();
        let b = Uuid::now_v7();
        let steer = |session| E::TurnSteered {
            session,
            run: 0,
            text: "more".into(),
            origin: None,
        };
        for _ in 0..256 {
            assert!(!out.session(a, &steer(a)).unwrap());
        }
        out.send(&E::Notice("ready".into()), &[]).unwrap();
        assert!(!out.session(b, &steer(b)).unwrap());
        assert!(out.session(a, &steer(a)).unwrap());
        let mut queue = out.queue.lock().unwrap();
        assert!(matches!(queue.pop(), Some(Frame::Control(_))));
        assert_eq!(queue.pop().unwrap().session(), Some(b));
        assert!(queue.pop().is_none());
    }

    #[test]
    fn slow_viewer_gets_one_reset_without_losing_control_frames() {
        let (out, _rx) = Outbox::new();
        let data = vec![b'x'; 8192];
        let mut next = None;
        for seq in 0..256 {
            if seq == 100 {
                out.send(&E::Notice("ready".into()), &[]).unwrap();
            }
            let event = E::TerminalOutput {
                id: 1,
                seq,
                len: 8192,
            };
            next = out
                .pty(1, &event, &data, || {
                    let terminal = naive_protocol::Terminal {
                        id: 1,
                        title: String::new(),
                        cwd: HostPath("/".into()),
                        argv: vec![],
                        size: terminal::size(Default::default()),
                    };
                    Ok((
                        TerminalSnapshot {
                            terminal,
                            next_seq: 256,
                            len: 4,
                            exited: false,
                            status: None,
                        },
                        b"last".to_vec(),
                    ))
                })
                .unwrap();
            if next.is_some() {
                break;
            }
        }
        assert_eq!(next, Some(256));
        let mut queue = out.queue.lock().unwrap();
        assert!(matches!(queue.pop(), Some(Frame::Control(_))));
        let Some(Frame::Reset(1, data)) = queue.pop() else {
            panic!("missing replay")
        };
        let mut bytes = data.as_slice();
        assert!(
            matches!(frame::decode::<E>(&mut bytes).unwrap(), Some(E::TerminalReset(t)) if t.next_seq == 256)
        );
        assert_eq!(bytes, b"last");
        assert!(queue.pop().is_none());
    }
}
