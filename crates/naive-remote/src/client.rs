//! Call another computer over the route supplied by a transport.
use std::{
    collections::BTreeMap,
    io,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader, DuplexStream, join},
    net::TcpStream,
    process::{Child, Command},
    time::{Duration, Instant, timeout, timeout_at},
};

use crate::{
    hex, host_name,
    identity::Identity,
    tunnel::{Expect, Peer, initiate},
};

/// A transport may first have to find the other computer.
const ANSWER: Duration = Duration::from_secs(20);

const DIRECT_WITH_FALLBACK: Duration = Duration::from_secs(3);

/// A direct endpoint, a command with piped stdin and stdout, or both.
#[derive(Debug, Clone, Deserialize)]
pub struct Route {
    #[serde(default)]
    tcp: Option<String>,
    #[serde(default)]
    command: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

/// A computer that this one is paired with.
#[derive(Debug, Clone, Deserialize)]
pub struct Target {
    pub name: String,
    /// Its public key, in hexadecimal.
    key: String,
    #[serde(flatten)]
    route: Route,
}

/// What the plugin knows before pairing.
#[derive(Debug, Deserialize)]
pub struct Invitation {
    code: Option<String>,
    /// How this computer introduces itself.
    #[serde(default)]
    name: Option<String>,
    #[serde(flatten)]
    route: Route,
}

#[derive(Debug, Serialize)]
pub struct Paired {
    key: String,
    name: String,
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

impl Route {
    fn answer_deadline(&self, started: Instant) -> Instant {
        if self.command.is_empty() {
            started + ANSWER
        } else {
            Instant::now() + ANSWER
        }
    }

    async fn open(&self) -> io::Result<(Option<Call>, Box<dyn Stream>)> {
        let mut failure = None;
        if let Some(addr) = self.tcp.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let wait = if self.command.is_empty() {
                ANSWER
            } else {
                DIRECT_WITH_FALLBACK
            };
            match timeout(wait, TcpStream::connect(addr))
                .await
                .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
            {
                Ok(stream) => {
                    stream.set_nodelay(true).map_err(|e| tcp_error(addr, e))?;
                    return Ok((None, Box::new(stream)));
                }
                Err(error) => {
                    let error = tcp_error(addr, error);
                    if self.command.is_empty() {
                        return Err(error);
                    }
                    failure = Some(error);
                }
            }
        }
        let (mut call, stream) =
            Call::start(self).map_err(|e| with_tcp_error(failure.as_ref(), e))?;
        call.failure = failure;
        Ok((Some(call), Box::new(stream)))
    }
}

fn network_kind(error: &io::Error) -> io::ErrorKind {
    match error.kind() {
        io::ErrorKind::BrokenPipe => io::ErrorKind::ConnectionReset,
        kind => kind,
    }
}

fn tcp_error(addr: &str, error: io::Error) -> io::Error {
    let message = match error.kind() {
        io::ErrorKind::PermissionDenied => format!("TCP {addr} · Local network access denied"),
        _ => format!("TCP {addr} · {error}"),
    };
    io::Error::new(network_kind(&error), message)
}

fn with_tcp_error(failure: Option<&io::Error>, error: io::Error) -> io::Error {
    match failure {
        Some(tcp) => io::Error::new(error.kind(), format!("{tcp} · Command failed · {error}")),
        None => error,
    }
}

struct Call {
    failure: Option<io::Error>,
    child: Child,
    /// The last thing the transport complained about.
    complaint: Arc<Mutex<Option<String>>>,
}

impl Call {
    fn start(route: &Route) -> io::Result<(Self, impl AsyncRead + AsyncWrite + Unpin + use<>)> {
        let (program, args) = route
            .command
            .split_first()
            .filter(|(program, _)| !program.trim().is_empty())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "The transport must supply a TCP address or command",
                )
            })?;
        let mut child = Command::new(program)
            .args(args)
            .envs(&route.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| {
                io::Error::new(network_kind(&error), format!("{program} · {error}"))
            })?;
        let stream = join(
            child.stdout.take().expect("piped stdout"),
            child.stdin.take().expect("piped stdin"),
        );
        let complaint = Arc::new(Mutex::new(None));
        let mut lines = BufReader::new(child.stderr.take().expect("piped stderr")).lines();
        let last = complaint.clone();
        tokio::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                if !line.trim().is_empty() {
                    *last.lock().unwrap_or_else(|e| e.into_inner()) = Some(line.trim().to_owned());
                }
            }
        });
        Ok((
            Self {
                child,
                complaint,
                failure: None,
            },
            stream,
        ))
    }

    /// Prefer what the transport said over a stream that merely ended.
    async fn explain(call: Option<Self>, error: io::Error, otherwise: &str) -> io::Error {
        if error.kind() == io::ErrorKind::PermissionDenied {
            return error;
        }
        let kind = network_kind(&error);
        let Some(mut call) = call else {
            return io::Error::new(kind, otherwise.to_owned());
        };
        let _ = timeout(Duration::from_millis(300), call.child.wait()).await;
        tokio::task::yield_now().await;
        let said = call
            .complaint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        with_tcp_error(
            call.failure.as_ref(),
            io::Error::new(kind, said.unwrap_or_else(|| otherwise.into())),
        )
    }
}

async fn call(
    data: &Path,
    route: &Route,
    expect: Expect<'_>,
    name: &str,
    otherwise: &str,
) -> io::Result<(Option<Call>, Box<dyn Stream>, Peer)> {
    let dir = data.to_owned();
    let identity = tokio::task::spawn_blocking(move || Identity::open(&dir)).await??;
    let started = Instant::now();
    let (call, mut net) = route.open().await?;
    let result = timeout_at(
        route.answer_deadline(started),
        initiate(&mut net, &identity, expect, name),
    )
    .await;
    match result {
        Ok(Ok(peer)) => Ok((call, net, peer)),
        Ok(Err(error)) => Err(Call::explain(call, error, otherwise).await),
        Err(_) => {
            let error = io::Error::from(io::ErrorKind::TimedOut);
            Err(Call::explain(call, error, "It did not answer in time").await)
        }
    }
}

/// Exchange keys using a code or transport authorization.
pub async fn pair(data: &Path, invitation: &Invitation, auto: bool) -> io::Result<Paired> {
    let name = invitation.name.clone().unwrap_or_else(host_name);
    let otherwise = "No answer. Check the code, which works once for 10 minutes, and that Naive is still sharing there";
    let (expect, otherwise) = match (auto, invitation.code.as_deref()) {
        (true, None) => (
            Expect::Auto,
            "No answer. Check that Naive is open and sharing there",
        ),
        (false, Some(code)) => (Expect::Code(code), otherwise),
        _ => return Err(io::Error::other("Supply either a pairing code or --auto")),
    };
    let (_call, _net, peer) = call(data, &invitation.route, expect, &name, otherwise).await?;
    Ok(Paired {
        key: hex(&peer.key),
        name: crate::clean(&peer.name),
    })
}

/// Open a stream to the workspace of a paired computer.
pub async fn connect(data: &Path, target: &Target) -> io::Result<DuplexStream> {
    let key = unhex(&target.key)
        .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "Pair it again"))?;
    let otherwise = "No answer. Check that Naive is open and sharing there";
    let expect = Expect::Key(&key);
    let (call, net, peer) = call(data, &target.route, expect, &host_name(), otherwise).await?;
    let (local, stream) = tokio::io::duplex(1 << 16);
    tokio::spawn(async move {
        let _ = peer.tunnel.carry(net, local).await;
        drop(call);
    });
    Ok(stream)
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    #[expect(
        clippy::chunks_exact_to_as_chunks,
        reason = "The hex decoder consumes byte slices and rejects the iterator's remainder before parsing"
    )]
    let digits = text.as_bytes().chunks_exact(2);
    if !digits.remainder().is_empty() || !text.as_bytes().iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    digits
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tunnel::{Greeting, Mode, respond};
    use serde_json::json;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt, duplex},
        net::{TcpListener, TcpSocket},
    };

    #[test]
    fn hex_requires_complete_ascii_byte_pairs() {
        assert_eq!(unhex("00aAFf"), Some(vec![0, 170, 255]));
        for text in ["abc", "+a", "0x", "é", "ab-1"] {
            assert_eq!(unhex(text), None, "{text}");
        }
    }

    async fn answer(listener: &TcpListener, host: &Identity) -> io::Result<(Peer, TcpStream)> {
        let (mut net, _) = timeout(Duration::from_secs(5), listener.accept()).await??;
        let mut peer = respond(&mut net, host, Some("ABCD")).await?;
        let greeting = Greeting {
            name: "desk".into(),
            refused: None,
        };
        peer.tunnel.send(&mut net, &greeting).await?;
        Ok((peer, net))
    }

    #[tokio::test]
    async fn direct_pairing_and_attach_carry_bytes_until_shutdown() {
        let dir = tempfile::tempdir().unwrap();
        let host = Identity::generate().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let key = hex(&host.public());
        for (code, mode) in [(Some("ABCD"), Mode::Pair), (None, Mode::Auto)] {
            let invitation = serde_json::from_value(json!({"tcp": addr, "code": code})).unwrap();
            let (paired, accepted) = tokio::join!(
                pair(dir.path(), &invitation, code.is_none()),
                answer(&listener, &host)
            );
            assert_eq!(paired.unwrap().key, key);
            assert_eq!(accepted.unwrap().0.mode, mode);
        }

        let target = serde_json::from_value(json!({"name":"desk", "tcp":addr, "key":key})).unwrap();
        let (client, accepted) =
            tokio::join!(connect(dir.path(), &target), answer(&listener, &host));
        let mut client = client.unwrap();
        let (peer, net) = accepted.unwrap();
        assert_eq!(peer.mode, Mode::Attach);
        let (mut workspace, local) = duplex(64);
        let task = tokio::spawn(peer.tunnel.carry(net, local));
        client.write_all(b"hello").await.unwrap();
        client.shutdown().await.unwrap();
        let mut received = String::new();
        timeout(
            Duration::from_secs(5),
            workspace.read_to_string(&mut received),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(received, "hello");
        workspace.shutdown().await.unwrap();
        task.await.unwrap().unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn unavailable_tcp_uses_the_command_and_reports_both_failures() {
        let socket = TcpSocket::new_v4().unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = socket.local_addr().unwrap();
        let mut route: Route = serde_json::from_value(json!({"tcp":addr})).unwrap();
        let error = route.open().await.err().unwrap();
        assert!(matches!(
            error.kind(),
            io::ErrorKind::ConnectionRefused | io::ErrorKind::TimedOut
        ));
        assert!(error.to_string().contains(&addr.to_string()));

        route.command = vec!["cat".into()];
        let start = tokio::time::Instant::now();
        let (child, mut stream) = route.open().await.unwrap();
        assert!(start.elapsed() <= DIRECT_WITH_FALLBACK);
        assert!(child.is_some());
        stream.write_all(b"hi").await.unwrap();
        let mut bytes = [0; 2];
        stream.read_exact(&mut bytes).await.unwrap();
        assert_eq!(&bytes, b"hi");

        route.command = vec!["/missing/transport".into()];
        let message = route.open().await.err().unwrap().to_string();
        assert!(message.contains(&addr.to_string()) && message.contains("/missing/transport"));
    }

    #[tokio::test]
    async fn wrong_key_and_wrong_code_never_run_the_command() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("spawned");
        let host = Identity::generate().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let route = serde_json::from_value(json!({
            "tcp": listener.local_addr().unwrap(),
            "command": ["touch", marker]
        }))
        .unwrap();
        let target = Target {
            name: "desk".into(),
            key: "00".repeat(32),
            route,
        };
        let (result, accepted) =
            tokio::join!(connect(dir.path(), &target), answer(&listener, &host));
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert!(accepted.is_err());
        let invitation = Invitation {
            route: target.route,
            name: None,
            code: Some("wrong".into()),
        };
        let (result, accepted) = tokio::join!(
            pair(dir.path(), &invitation, false),
            answer(&listener, &host)
        );
        assert!(result.is_err() && accepted.is_err());
        assert!(!marker.exists());
    }

    #[tokio::test]
    async fn empty_routes_are_invalid() {
        for value in [
            json!({}),
            json!({"tcp":"  ", "command":[]}),
            json!({"command":[""]}),
        ] {
            let route: Route = serde_json::from_value(value).unwrap();
            let error = route.open().await.err().unwrap();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        }
    }

    #[tokio::test]
    async fn a_broken_handshake_pipe_is_a_network_reset() {
        let error = Call::explain(None, io::ErrorKind::BrokenPipe.into(), "No answer").await;
        assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
        assert_eq!(error.to_string(), "No answer");
    }

    #[test]
    fn local_tcp_denial_is_distinct_from_remote_permission_denied() {
        let error = tcp_error("desk:4281", io::ErrorKind::PermissionDenied.into());
        assert_eq!(
            error.to_string(),
            "TCP desk:4281 · Local network access denied"
        );
        let reset = tcp_error("desk:4281", io::ErrorKind::BrokenPipe.into());
        assert_eq!(reset.kind(), io::ErrorKind::ConnectionReset);
    }

    #[tokio::test(start_paused = true)]
    async fn tcp_only_dial_time_counts_against_the_handshake_deadline() {
        let mut route: Route = serde_json::from_value(json!({"tcp":"desk:4281"})).unwrap();
        let start = Instant::now();
        tokio::time::advance(DIRECT_WITH_FALLBACK).await;
        assert_eq!(route.answer_deadline(start), start + ANSWER);
        route.command = vec!["relay".into()];
        assert_eq!(route.answer_deadline(start), Instant::now() + ANSWER);
    }
}
