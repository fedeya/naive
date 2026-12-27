//! Let paired computers into the workspace. A Lua plugin starts this process
//! and talks to it over stdio, one JSON object per line.
use std::{
    collections::HashMap,
    io,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream, UnixStream},
    sync::{Semaphore, mpsc, watch},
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
#[serde(tag = "type", rename_all = "lowercase")]
enum Input {
    /// Show a code that pairs one computer.
    Code,
    Devices,
    Revoke {
        key: String,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Output {
    Ready,
    Failed { reply: &'static str, error: String },
    Code { code: String },
    Devices { devices: Vec<Entry> },
    Paired { name: String },
    Connected { name: String },
}

#[derive(Debug, Serialize)]
struct Entry {
    key: String,
    name: String,
    paired: u64,
    connected: bool,
}

struct Gateway {
    name: String,
    identity: Identity,
    socket: PathBuf,
    devices: Mutex<Devices>,
    connected: Mutex<HashMap<String, usize>>,
    /// Changes after every revocation.
    revoked: watch::Sender<()>,
    output: mpsc::UnboundedSender<Output>,
}

/// Serve until the plugin closes stdin. Only this computer can connect. A
/// transport has to make the port reachable.
#[tokio::main]
pub async fn serve(
    data: &Path,
    port: u16,
    socket: PathBuf,
    name: Option<String>,
) -> io::Result<()> {
    let listener = listen(port).await?;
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
        name: name.map_or_else(host_name, |name| crate::clean(&name)),
        identity,
        socket: crate::socket(&socket),
        devices: Mutex::new(devices),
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
            let worker = gateway.clone();
            if let Err(error) = tokio::task::spawn_blocking(move || worker.receive(input)).await? {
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
async fn listen(port: u16) -> io::Result<TcpListener> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
            Err(e) if e.kind() == io::ErrorKind::AddrInUse && Instant::now() < deadline => {
                sleep(Duration::from_millis(100)).await;
            }
            result => {
                return result.map_err(|e| io::Error::new(e.kind(), format!("Port {port} · {e}")));
            }
        }
    }
}

/// Counts a connection for as long as it lasts.
struct Presence<'a>(&'a Gateway, String);

impl Drop for Presence<'_> {
    fn drop(&mut self) {
        let mut connected = self.0.connected.lock().unwrap();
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

    fn receive(&self, input: Input) -> io::Result<()> {
        match input {
            Input::Code => {
                let code = self.devices.lock().unwrap().offer(Instant::now())?;
                self.say(Output::Code { code });
            }
            Input::Devices => self.list(),
            Input::Revoke { key } => {
                let result = self.devices.lock().unwrap().revoke(&key);
                self.revoked.send_replace(());
                result?;
                self.list();
            }
        }
        Ok(())
    }

    fn list(&self) {
        let connected = self.connected.lock().unwrap();
        let devices = self.devices.lock().unwrap();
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

    async fn answer(self: Arc<Self>, mut net: TcpStream, permit: impl Send) -> io::Result<()> {
        net.set_nodelay(true)?;
        let code = self
            .devices
            .lock()
            .unwrap()
            .offered(Instant::now())
            .map(str::to_owned);
        let greeting = respond(&mut net, &self.identity, code.as_deref());
        let mut peer = timeout(HANDSHAKE, greeting).await??;
        drop(permit);
        let key = hex(&peer.key);
        let mut greeting = Greeting {
            name: self.name.clone(),
            refused: None,
        };

        if peer.mode == Mode::Pair {
            let gateway = self.clone();
            let name = crate::clean(&peer.name);
            let paired = tokio::task::spawn_blocking(move || {
                gateway.devices.lock().unwrap().pair(
                    code.as_deref().unwrap_or_default(),
                    key,
                    &name,
                    Instant::now(),
                )
            })
            .await?;
            let paired = paired.unwrap_or_else(|error| {
                eprintln!("{error}");
                false
            });
            greeting.refused = (!paired).then(|| "Ask for another code and try again".into());
            peer.tunnel.send(&mut net, &greeting).await?;
            if paired {
                let name = crate::clean(&peer.name);
                self.say(Output::Paired { name });
            }
            return net.shutdown().await;
        }

        let mut revoked = self.revoked.subscribe();
        let Some(name) = self.allowed(&key) else {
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
            let mut connected = self.connected.lock().unwrap();
            let count = connected.entry(key.clone()).or_default();
            *count += 1;
            *count == 1
        };
        let presence = Presence(&self, key);
        if first {
            self.say(Output::Connected { name });
        }
        let gone = async {
            while self.allowed(&presence.1).is_some() {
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

    fn allowed(&self, key: &str) -> Option<String> {
        let devices = self.devices.lock().unwrap();
        devices.find(key).map(|device| device.name.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tunnel::{Expect, initiate};
    use tokio::{io::AsyncReadExt, net::UnixListener};

    #[tokio::test]
    async fn a_paired_computer_reaches_the_workspace_until_it_is_revoked() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let socket = dir.path().join("workspace.sock");
        let workspace = UnixListener::bind(&socket).unwrap();
        let listener = listen(0).await.unwrap();
        let address = listener.local_addr().unwrap();
        let (output, mut said) = mpsc::unbounded_channel();
        let gateway = Arc::new(Gateway {
            name: "work".into(),
            identity: Identity::generate().unwrap(),
            socket,
            devices: Mutex::new(Devices::open(dir.path().join("devices.json")).unwrap()),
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

        gateway.receive(Input::Code).unwrap();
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
        gateway.receive(Input::Devices).unwrap();
        let Some(Output::Devices { devices }) = said.recv().await else {
            panic!()
        };
        assert!(devices[0].connected);

        let key = devices[0].key.clone();
        gateway.receive(Input::Revoke { key }).unwrap();
        assert_eq!(near.read(&mut bytes).await.unwrap(), 0);
        assert_eq!(inside.read(&mut bytes).await.unwrap(), 0);
    }
}
