//! A short-lived connection carries one window operation from a live PTY.
//! The UI thread resolves focus against its current frame, never a client-provided pane.
use std::{io, num::NonZeroU16, path::PathBuf};

use naive_client::{App, Command, Direction, WindowAction};
use naive_runtime::Runtime;
use naive_tui::Tui;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

#[derive(Clone, Copy, Debug, clap::ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowDirection {
    Left,
    Right,
    Up,
    Down,
}

impl From<WindowDirection> for Direction {
    fn from(value: WindowDirection) -> Self {
        match value {
            WindowDirection::Left => Self::Left,
            WindowDirection::Right => Self::Right,
            WindowDirection::Up => Self::Up,
            WindowDirection::Down => Self::Down,
        }
    }
}

#[derive(Debug, clap::Subcommand, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum Window {
    /// Move to an adjacent panel, returning failure at the edge.
    Focus { direction: WindowDirection },
    /// Move the nearest divider on this axis by a number of cells.
    Resize {
        direction: WindowDirection,
        #[arg(default_value = "1")]
        cells: NonZeroU16,
    },
    /// Toggle zoom inside the current window group.
    Zoom,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    terminal: u64,
    window: Window,
}

type Reply = Result<(), &'static str>;

pub struct Request {
    message: Message,
    reply: oneshot::Sender<Reply>,
}

impl Request {
    pub fn terminal(&self) -> u64 {
        self.message.terminal
    }
    pub fn pending(&self) -> bool {
        !self.reply.is_closed()
    }
    pub fn message(&self) -> serde_json::Result<serde_json::Value> {
        serde_json::to_value(&self.message)
    }
    pub fn finish(self, accepted: bool) {
        let _ = self.reply.send(if accepted {
            Ok(())
        } else {
            Err("Window action unavailable")
        });
    }
    pub fn local(
        message: serde_json::Value,
        tui: &Tui,
        app: &mut App,
        runtime: &mut Runtime,
    ) -> serde_json::Result<(Option<Command>, bool)> {
        let (reply, mut rx) = oneshot::channel();
        let cmd = Self {
            message: serde_json::from_value(message)?,
            reply,
        }
        .apply(tui, app, runtime);
        Ok((cmd, matches!(rx.try_recv(), Ok(Ok(())))))
    }

    pub fn apply(self, tui: &Tui, app: &mut App, runtime: &mut Runtime) -> Option<Command> {
        if self.reply.is_closed() {
            return None;
        }
        if !tui.controls_window(app, self.message.terminal) {
            let _ = self
                .reply
                .send(Err("Terminal does not control the focused split"));
            return None;
        }
        let result = match self.message.window {
            Window::Focus { direction } => {
                let cmd = tui.navigate(app, direction.into());
                let _ = self
                    .reply
                    .send(cmd.as_ref().map(|_| ()).ok_or("No adjacent panel"));
                return cmd;
            }
            Window::Resize { direction, cells } => runtime.try_window_action(
                app,
                WindowAction::ResizeCells(direction.into(), cells.get()),
            ),
            Window::Zoom => runtime.try_zoom(app),
        };
        let _ = self.reply.send(result);
        None
    }
}

pub struct Server {
    pub path: Option<PathBuf>,
    pub requests: mpsc::Receiver<Request>,
    #[cfg(unix)]
    pub directory: tempfile::TempDir,
}

#[cfg(not(unix))]
impl Server {
    pub fn start() -> io::Result<Self> {
        Ok(Self {
            path: None,
            requests: mpsc::channel(1).1,
        })
    }
}

#[cfg(not(unix))]
pub fn send(_: Window) -> io::Result<()> {
    Err(io::Error::other("Window control requires Unix sockets"))
}

#[cfg(unix)]
pub use unix::send;

#[cfg(unix)]
mod unix {
    use super::*;
    use std::{env, fs::Permissions, os::unix::fs::PermissionsExt};
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::{UnixListener, UnixStream},
        task::JoinSet,
        time::{Duration, timeout},
    };

    const TIMEOUT: Duration = Duration::from_millis(500);

    impl Server {
        pub fn start() -> io::Result<Self> {
            let dir = tempfile::Builder::new()
                .prefix("naive-")
                .permissions(Permissions::from_mode(0o700))
                .tempdir_in("/tmp")?;
            let path = dir.path().join("control.sock");
            let listener = UnixListener::bind(&path)?;
            let (tx, requests) = mpsc::channel(16);
            tokio::spawn(async move {
                let mut connections = JoinSet::new();
                loop {
                    tokio::select! {
                        _ = tx.closed() => break,
                        Some(_) = connections.join_next(), if !connections.is_empty() => {}
                        result = listener.accept(), if connections.len() < 16 => {
                            let Ok((stream, _)) = result else { break };
                            connections.spawn(timeout(TIMEOUT, handle(stream, tx.clone())));
                        }
                    }
                }
            });
            Ok(Self {
                path: Some(path),
                requests,
                directory: dir,
            })
        }
    }

    async fn line(stream: &mut UnixStream) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        BufReader::new(stream.take(512))
            .read_until(b'\n', &mut bytes)
            .await?;
        if bytes.pop() != Some(b'\n') {
            return Err(io::Error::other("Invalid window control frame"));
        }
        Ok(bytes)
    }

    async fn handle(mut stream: UnixStream, tx: mpsc::Sender<Request>) -> io::Result<()> {
        let message = serde_json::from_slice(&line(&mut stream).await?)?;
        let (reply, result) = oneshot::channel();
        tx.send(Request { message, reply })
            .await
            .map_err(|_| io::Error::other("Workspace closed"))?;
        let response = match result.await {
            Ok(Ok(())) => "ok",
            Ok(Err(reason)) => reason,
            Err(_) => "Workspace closed",
        };
        stream.write_all(format!("{response}\n").as_bytes()).await
    }

    #[tokio::main(flavor = "current_thread")]
    pub async fn send(window: Window) -> io::Result<()> {
        let missing = || io::Error::other("Run this command inside a Naive terminal");
        let socket = env::var_os("NAIVE_SOCKET").ok_or_else(missing)?;
        let terminal = env::var("NAIVE_TERMINAL_ID")
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or_else(missing)?;
        timeout(TIMEOUT, async {
            let mut stream = UnixStream::connect(socket).await?;
            let mut request = serde_json::to_vec(&Message { terminal, window })?;
            request.push(b'\n');
            stream
                .write_all(&request)
                .await
                .map_err(|_| io::Error::other("Window control connection closed"))?;
            let response = line(&mut stream).await?;
            match response.as_slice() {
                b"ok" => Ok(()),
                other => Err(io::Error::other(
                    String::from_utf8_lossy(other).into_owned(),
                )),
            }
        })
        .await?
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::UnixStream,
        time::{Duration, timeout},
    };

    #[tokio::test]
    async fn private_socket_accepts_one_bounded_request_and_returns_the_hosts_decision() {
        let mut server = Server::start().unwrap();
        let path = server.path.clone().unwrap();
        assert_eq!(
            path.parent()
                .unwrap()
                .metadata()
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        let mut stalled = UnixStream::connect(&path).await.unwrap();
        stalled.write_all(b"{").await.unwrap();
        for invalid in [b"{}\n".to_vec(), vec![b'x'; 512]] {
            let mut bad = UnixStream::connect(&path).await.unwrap();
            bad.write_all(&invalid).await.unwrap();
            let mut line = String::new();
            let read = timeout(
                Duration::from_secs(2),
                BufReader::new(bad).read_line(&mut line),
            )
            .await
            .unwrap();
            assert!(matches!(read, Ok(0) | Err(_)));
        }
        let mut client = UnixStream::connect(&path).await.unwrap();
        client
            .write_all(br#"{"terminal":41,"window":{"action":"focus","direction":"down"}}"#)
            .await
            .unwrap();
        client.write_all(b"\n").await.unwrap();
        let req = timeout(Duration::from_secs(2), server.requests.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(req.message.terminal, 41);
        assert!(matches!(
            req.message.window,
            Window::Focus {
                direction: WindowDirection::Down
            }
        ));
        req.reply.send(Err("No adjacent panel")).unwrap();
        let mut response = String::new();
        BufReader::new(client)
            .read_line(&mut response)
            .await
            .unwrap();
        assert_eq!(response, "No adjacent panel\n");
        drop(server);
        assert!(!path.exists());
    }
}
