//! Let paired computers into the workspace. A Lua plugin starts this process
//! and talks to it over stdio, one JSON object per line.
use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream, UnixStream},
    sync::{Mutex as AsyncMutex, Semaphore, mpsc, oneshot, watch},
    time::{Duration, sleep, timeout},
};

use crate::{
    devices::Devices,
    hex, host_name,
    identity::Identity,
    tunnel::{Greeting, Mode, respond},
};

const HANDSHAKE: Duration = Duration::from_secs(20);
/// Strangers can reach the port through a transport that lets them.
const WAITING: usize = 16;

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Input {
    /// Show a code that pairs one computer.
    Code,
    PairDecision {
        id: u64,
        allow: bool,
    },
    Devices,
    Revoke {
        key: String,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Output {
    Ready,
    PairRequest {
        id: u64,
        key: String,
        name: String,
        peer: SocketAddr,
    },
    Failed {
        reply: &'static str,
        error: String,
    },
    Code {
        code: String,
    },
    Devices {
        devices: Vec<Entry>,
    },
    Paired {
        name: String,
    },
    Connected {
        name: String,
    },
}

#[derive(Debug, Serialize)]
struct Entry {
    key: String,
    name: String,
    paired: u64,
    connected: bool,
}

#[derive(Default)]
struct Decisions {
    next: u64,
    pending: HashMap<u64, oneshot::Sender<bool>>,
}

struct Gateway {
    decisions: Option<Mutex<Decisions>>,
    decision_timeout: Duration,
    name: String,
    identity: Identity,
    socket: PathBuf,
    devices: Arc<AsyncMutex<Devices>>,
    connected: Mutex<HashMap<String, usize>>,
    /// Changes after every revocation.
    revoked: watch::Sender<()>,
    output: mpsc::UnboundedSender<Output>,
}

/// Serve until the plugin closes stdin. The transport chooses the listening address.
pub async fn serve(
    data: &Path,
    address: SocketAddr,
    socket: PathBuf,
    name: Option<String>,
    authorize: bool,
) -> io::Result<()> {
    let listener = listen(address).await?;
    let (output, mut messages) = mpsc::unbounded_channel();
    let dir = data.to_owned();
    let (identity, devices) = tokio::task::spawn_blocking(move || -> io::Result<_> {
        Ok((
            Identity::open(&dir)?,
            Devices::open(dir.join("remote-devices.json"))?,
        ))
    })
    .await??;
    let gateway = Arc::new(Gateway {
        decisions: authorize.then(Mutex::default),
        decision_timeout: Duration::from_secs(10),
        name: name.map_or_else(host_name, |name| crate::clean(&name)),
        identity,
        socket: crate::socket(&socket),
        devices: Arc::new(AsyncMutex::new(devices)),
        connected: Mutex::default(),
        revoked: watch::channel(()).0,
        output,
    });
    gateway.say(Output::Ready);

    let write = async {
        let mut stdout = tokio::io::stdout();
        while let Some(message) = messages.recv().await {
            let mut line = serde_json::to_vec(&message)?;
            line.push(b'\n');
            stdout.write_all(&line).await?;
            stdout.flush().await?;
        }
        Ok(())
    };
    let read = async {
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        while let Some(line) = lines.next_line().await? {
            let input: Input = serde_json::from_str(&line)?;
            let reply = if matches!(input, Input::Code) {
                "code"
            } else {
                "devices"
            };
            if let Err(error) = gateway.receive(input).await {
                gateway.say(Output::Failed {
                    reply,
                    error: error.to_string(),
                });
            }
        }
        Ok(())
    };
    tokio::select! {
        result = write => result,
        result = read => result,
        () = gateway.accept(&listener) => Ok(()),
    }
}

/// After a restart, the previous process may still be leaving the port.
async fn listen(address: SocketAddr) -> io::Result<TcpListener> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match TcpListener::bind(address).await {
            Err(e) if e.kind() == io::ErrorKind::AddrInUse && Instant::now() < deadline => {
                sleep(Duration::from_millis(100)).await;
            }
            result => {
                return result
                    .map_err(|e| io::Error::new(e.kind(), format!("Listen {address} · {e}")));
            }
        }
    }
}

/// Counts a connection for as long as it lasts.
struct Presence<'a>(&'a Gateway, String);

impl Drop for Presence<'_> {
    fn drop(&mut self) {
        let mut connected = self.0.connected.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = connected.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                connected.remove(&self.1);
            }
        }
    }
}

impl Gateway {
    fn say(&self, message: Output) {
        let _ = self.output.send(message);
    }

    async fn receive(&self, input: Input) -> io::Result<()> {
        match input {
            Input::Code => {
                let code = self.devices.lock().await.offer(Instant::now())?;
                self.say(Output::Code { code });
            }
            Input::PairDecision { id, allow } => {
                if let Some(decisions) = &self.decisions
                    && let Some(reply) = decisions
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .pending
                        .remove(&id)
                {
                    let _ = reply.send(allow);
                }
            }
            Input::Devices => self.list().await,
            Input::Revoke { key } => {
                let mut devices = self.devices.clone().lock_owned().await;
                let result = tokio::task::spawn_blocking(move || devices.revoke(&key)).await?;
                self.revoked.send_replace(());
                result?;
                self.list().await;
            }
        }
        Ok(())
    }

    async fn list(&self) {
        let devices = self.devices.lock().await;
        let connected = self.connected.lock().unwrap_or_else(|e| e.into_inner());
        let entry = |device: &crate::devices::Device| Entry {
            key: device.key.clone(),
            name: device.name.clone(),
            paired: device.paired,
            connected: connected.contains_key(&device.key),
        };
        self.say(Output::Devices {
            devices: devices.list().iter().map(entry).collect(),
        });
    }

    async fn accept(self: &Arc<Self>, listener: &TcpListener) {
        let waiting = Arc::new(Semaphore::new(WAITING));
        loop {
            let permit = waiting.clone().acquire_owned().await;
            let Ok((stream, _)) = listener.accept().await else {
                sleep(Duration::from_millis(100)).await;
                continue;
            };
            let gateway = self.clone();
            tokio::spawn(async move {
                let _ = gateway.answer(stream, permit).await;
            });
        }
    }

    async fn approved(&self, key: &str, name: &str, peer: SocketAddr) -> bool {
        let Some(decisions) = &self.decisions else {
            return false;
        };
        let (send, receive) = oneshot::channel();
        let id = {
            let devices = self.devices.lock().await;
            if devices.revoked(key) {
                return false;
            }
            let mut decisions = decisions.lock().unwrap_or_else(|e| e.into_inner());
            decisions.next += 1;
            let id = decisions.next;
            decisions.pending.insert(id, send);
            self.say(Output::PairRequest {
                id,
                key: key.to_owned(),
                name: name.to_owned(),
                peer,
            });
            id
        };
        let result = timeout(self.decision_timeout, receive).await;
        decisions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .remove(&id);
        matches!(result, Ok(Ok(true)))
    }

    async fn answer(self: Arc<Self>, mut net: TcpStream, permit: impl Send) -> io::Result<()> {
        net.set_nodelay(true)?;
        let code = self
            .devices
            .lock()
            .await
            .offered(Instant::now())
            .map(str::to_owned);
        let greeting = respond(&mut net, &self.identity, code.as_deref());
        let mut peer = timeout(HANDSHAKE, greeting).await??;

        let key = hex(&peer.key);
        let mut greeting = Greeting {
            name: self.name.clone(),
            refused: None,
        };

        if peer.mode != Mode::Attach {
            let auto = peer.mode == Mode::Auto;
            let name = crate::clean(&peer.name);
            let paired = if auto && !self.approved(&key, &name, net.peer_addr()?).await {
                Ok(false)
            } else {
                let mut devices = self.devices.clone().lock_owned().await;
                tokio::task::spawn_blocking(move || {
                    if auto {
                        devices.authorize(key, &name)
                    } else {
                        devices.pair(
                            code.as_deref().unwrap_or_default(),
                            key,
                            &name,
                            Instant::now(),
                        )
                    }
                })
                .await?
            };
            let paired = paired.unwrap_or_else(|error| {
                eprintln!("{error}");
                false
            });
            greeting.refused = (!paired).then(|| {
                if auto {
                    "Pairing code required"
                } else {
                    "Ask for another code and try again"
                }
                .into()
            });
            peer.tunnel.send(&mut net, &greeting).await?;
            if paired {
                let name = crate::clean(&peer.name);
                self.say(Output::Paired { name });
            }
            return net.shutdown().await;
        }

        drop(permit);
        let mut revoked = self.revoked.subscribe();
        let Some(name) = self.allowed(&key).await else {
            greeting.refused =
                Some("This computer is no longer paired. Forget it here and pair again".into());
            peer.tunnel.send(&mut net, &greeting).await?;
            return net.shutdown().await;
        };
        let Ok(workspace) = UnixStream::connect(&self.socket).await else {
            greeting.refused = Some("Naive is closing there. Try again in a moment".into());
            peer.tunnel.send(&mut net, &greeting).await?;
            return net.shutdown().await;
        };
        peer.tunnel.send(&mut net, &greeting).await?;
        let first = {
            let mut connected = self.connected.lock().unwrap_or_else(|e| e.into_inner());
            let count = connected.entry(key.clone()).or_default();
            *count += 1;
            *count == 1
        };
        let presence = Presence(&self, key);
        if first {
            self.say(Output::Connected { name });
        }
        let gone = async {
            while self.allowed(&presence.1).await.is_some() {
                if revoked.changed().await.is_err() {
                    break;
                }
            }
        };
        tokio::select! {
            result = peer.tunnel.carry(net, workspace) => result,
            () = gone => Ok(()),
        }
    }

    async fn allowed(&self, key: &str) -> Option<String> {
        let devices = self.devices.lock().await;
        devices.find(key).map(|device| device.name.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tunnel::{Expect, initiate};
    use tokio::{io::AsyncReadExt, net::UnixListener};

    #[tokio::test]
    async fn bind_uses_the_selected_interface() {
        let listener = listen("[::1]:0".parse().unwrap()).await.unwrap();
        assert_eq!(
            listener.local_addr().unwrap().ip(),
            std::net::Ipv6Addr::LOCALHOST
        );
    }

    #[tokio::test]
    async fn automatic_pairing_requires_a_live_decision_and_respects_revocation() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let path = dir.path().join("remote-devices.json");
        std::fs::write(&path, r#"[{"key":"old","name":"desktop","paired":5}]"#).unwrap();
        let socket = dir.path().join("workspace.sock");
        let workspace = UnixListener::bind(&socket).unwrap();
        let laptop = Identity::generate().unwrap();
        let key = hex(&laptop.public());
        for authorize in [false, true] {
            let listener = listen("127.0.0.1:0".parse().unwrap()).await.unwrap();
            let address = listener.local_addr().unwrap();
            let (output, mut said) = mpsc::unbounded_channel();
            let gateway = Arc::new(Gateway {
                name: "work".into(),
                identity: Identity::generate().unwrap(),
                socket: socket.clone(),
                devices: Arc::new(AsyncMutex::new(Devices::open(path.clone()).unwrap())),
                connected: Mutex::default(),
                revoked: watch::channel(()).0,
                decisions: authorize.then(Mutex::default),
                decision_timeout: Duration::from_millis(250),
                output,
            });
            let server = gateway.clone();
            let task = tokio::spawn(async move { server.accept(&listener).await });
            let host = gateway.identity.public();
            let dial = || async { TcpStream::connect(address).await.unwrap() };
            let refused = |reply: io::Result<crate::tunnel::Peer>| {
                assert_eq!(reply.err().unwrap().to_string(), "Pairing code required");
            };
            if !authorize {
                refused(initiate(&mut dial().await, &laptop, Expect::Auto, "laptop").await);
                assert!(said.try_recv().is_err());
                task.abort();
                continue;
            }
            for decision in [None, Some(false), Some(true)] {
                let mut net = dial().await;
                let source = net.local_addr().unwrap();
                let request = async {
                    let Some(Output::PairRequest {
                        id,
                        key: offered,
                        name,
                        peer,
                    }) = said.recv().await
                    else {
                        panic!()
                    };
                    assert_eq!(offered, key);
                    assert_eq!(name, "laptop");
                    assert_eq!(peer, source);
                    if let Some(allow) = decision {
                        gateway
                            .receive(Input::PairDecision { id, allow })
                            .await
                            .unwrap();
                    }
                };
                let (result, ()) =
                    tokio::join!(initiate(&mut net, &laptop, Expect::Auto, "laptop"), request);
                if decision == Some(true) {
                    assert_eq!(result.unwrap().key, host);
                    assert!(matches!(said.recv().await, Some(Output::Paired { .. })));
                } else {
                    refused(result);
                    assert!(gateway.allowed(&key).await.is_none());
                }
                assert!(
                    gateway
                        .decisions
                        .as_ref()
                        .unwrap()
                        .lock()
                        .unwrap()
                        .pending
                        .is_empty()
                );
            }
            let saved = Devices::open(path.clone()).unwrap();
            assert!(saved.find("old").is_some() && saved.find(&key).is_some());
            let mut net = dial().await;
            let _peer = initiate(&mut net, &laptop, Expect::Key(&host), "laptop")
                .await
                .unwrap();
            let _session = workspace.accept().await.unwrap();
            assert!(matches!(said.recv().await, Some(Output::Connected { .. })));
            gateway
                .receive(Input::Revoke { key: key.clone() })
                .await
                .unwrap();
            assert!(matches!(said.recv().await, Some(Output::Devices { .. })));
            let mut reopened = Devices::open(path.clone()).unwrap();
            assert!(reopened.revoked(&key));
            assert!(!reopened.authorize(key.clone(), "late approval").unwrap());
            refused(initiate(&mut dial().await, &laptop, Expect::Auto, "laptop").await);
            assert!(said.try_recv().is_err());
            gateway.receive(Input::Code).await.unwrap();
            let Some(Output::Code { code }) = said.recv().await else {
                panic!()
            };
            initiate(&mut dial().await, &laptop, Expect::Code(&code), "laptop")
                .await
                .unwrap();
            assert!(!Devices::open(path.clone()).unwrap().revoked(&key));
            task.abort();
        }
    }

    #[tokio::test]
    async fn a_paired_computer_reaches_the_workspace_until_it_is_revoked() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let socket = dir.path().join("workspace.sock");
        let workspace = UnixListener::bind(&socket).unwrap();
        let listener = listen("127.0.0.1:0".parse().unwrap()).await.unwrap();
        let address = listener.local_addr().unwrap();
        let (output, mut said) = mpsc::unbounded_channel();
        let gateway = Arc::new(Gateway {
            decisions: None,
            decision_timeout: Duration::ZERO,
            name: "work".into(),
            identity: Identity::generate().unwrap(),
            socket,
            devices: Arc::new(AsyncMutex::new(
                Devices::open(dir.path().join("devices.json")).unwrap(),
            )),
            connected: Mutex::default(),
            revoked: watch::channel(()).0,
            output,
        });
        let server = gateway.clone();
        tokio::spawn(async move { server.accept(&listener).await });
        let host = gateway.identity.public();
        let laptop = Identity::generate().unwrap();
        let dial = || async { TcpStream::connect(address).await.unwrap() };

        let stranger = initiate(&mut dial().await, &laptop, Expect::Key(&host), "laptop").await;
        let error = stranger.err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(error.to_string().contains("no longer paired"));

        gateway.receive(Input::Code).await.unwrap();
        let Some(Output::Code { code }) = said.recv().await else {
            panic!()
        };
        for expected in [true, false] {
            let mut net = dial().await;
            let paired = initiate(&mut net, &laptop, Expect::Code(&code), "laptop").await;
            assert_eq!(paired.is_ok_and(|peer| peer.key == host), expected);
        }
        assert!(matches!(said.recv().await, Some(Output::Paired { name }) if name == "laptop"));

        let mut net = dial().await;
        let peer = initiate(&mut net, &laptop, Expect::Key(&host), "laptop")
            .await
            .unwrap();
        let (mut near, far) = tokio::io::duplex(64);
        tokio::spawn(peer.tunnel.carry(net, far));
        let (mut inside, _) = workspace.accept().await.unwrap();
        near.write_all(b"ping").await.unwrap();
        let mut bytes = [0; 4];
        inside.read_exact(&mut bytes).await.unwrap();
        assert_eq!(&bytes, b"ping");
        assert!(matches!(
            said.recv().await,
            Some(Output::Connected { name }) if name == "laptop"
        ));
        gateway.receive(Input::Devices).await.unwrap();
        let Some(Output::Devices { devices }) = said.recv().await else {
            panic!()
        };
        assert!(devices[0].connected);

        let key = devices[0].key.clone();
        gateway.receive(Input::Revoke { key }).await.unwrap();
        assert_eq!(near.read(&mut bytes).await.unwrap(), 0);
        assert_eq!(inside.read(&mut bytes).await.unwrap(), 0);
    }
}
