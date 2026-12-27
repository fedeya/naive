//! Call another computer through the command that a transport supplied.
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
    process::{Child, Command},
    time::{Duration, timeout},
};

use crate::{
    hex, host_name,
    identity::Identity,
    tunnel::{Expect, Peer, initiate},
};

/// A transport may first have to find the other computer.
const ANSWER: Duration = Duration::from_secs(20);

/// A program whose stdin and stdout lead to the other computer.
#[derive(Debug, Clone, Deserialize)]
pub struct Route {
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

struct Call {
    child: Child,
    /// The last thing the transport complained about.
    complaint: Arc<Mutex<Option<String>>>,
}

impl Call {
    fn start(route: &Route) -> io::Result<(Self, impl AsyncRead + AsyncWrite + Unpin + use<>)> {
        let (program, args) = route
            .command
            .split_first()
            .ok_or_else(|| io::Error::other("The transport returned no command"))?;
        let mut child = Command::new(program)
            .args(args)
            .envs(&route.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| io::Error::new(error.kind(), format!("{program} · {error}")))?;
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
                    *last.lock().unwrap() = Some(line.trim().to_owned());
                }
            }
        });
        Ok((Self { child, complaint }, stream))
    }

    /// Prefer what the transport said over a stream that merely ended.
    async fn explain(&mut self, error: io::Error, otherwise: &str) -> io::Error {
        if error.kind() == io::ErrorKind::PermissionDenied {
            return error;
        }
        let _ = timeout(Duration::from_millis(300), self.child.wait()).await;
        tokio::task::yield_now().await;
        let said = self.complaint.lock().unwrap().take();
        io::Error::new(error.kind(), said.unwrap_or_else(|| otherwise.into()))
    }
}

async fn call(
    data: &Path,
    route: &Route,
    expect: Expect<'_>,
    name: &str,
    otherwise: &str,
) -> io::Result<(Call, impl AsyncRead + AsyncWrite + Unpin + use<>, Peer)> {
    let dir = data.to_owned();
    let identity = tokio::task::spawn_blocking(move || Identity::open(&dir)).await??;
    let (mut call, mut net) = Call::start(route)?;
    let result = timeout(ANSWER, initiate(&mut net, &identity, expect, name)).await;
    match result {
        Ok(Ok(peer)) => Ok((call, net, peer)),
        Ok(Err(error)) => Err(call.explain(error, otherwise).await),
        Err(_) => {
            let error = io::Error::from(io::ErrorKind::TimedOut);
            Err(call.explain(error, "It did not answer in time").await)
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
    let digits = text.as_bytes().chunks(2);
    digits
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}
