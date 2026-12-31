//! An encrypted stream between two computers that know each other's keys. It
//! uses the Noise protocol, so whoever carries the bytes only sees noise.
use std::io;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use snow::{Builder, HandshakeState, StatelessTransportState};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, split},
    sync::Notify,
    time::{Duration, timeout},
};

use crate::{devices::normalize, identity::Identity};

pub const ATTACH: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";
/// Both sides prove that they know the code before they exchange keys.
const PAIR: &str = "Noise_XXpsk0_25519_ChaChaPoly_BLAKE2s";
/// Increase the last byte after any change to the messages before the answer.
const MAGIC: &[u8; 6] = b"naive\x02";

const CHUNK: usize = 16 * 1024;
const TAG: usize = 16;
/// An idle side still says that it is there.
const BEAT: Duration = Duration::from_secs(5);
/// Sleeping computers and dead networks leave connections open.
const SILENCE: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Attach = 0,
    Pair = 1,
    Auto = 2,
}

/// What each side says about itself once the connection is encrypted.
#[derive(Serialize, Deserialize, Debug)]
pub struct Greeting {
    pub name: String,
    /// Why the host does not let this computer in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

pub struct Tunnel {
    state: StatelessTransportState,
    sent: u64,
    received: u64,
}

/// A computer that proved to own its key.
pub struct Peer {
    pub tunnel: Tunnel,
    pub key: Vec<u8>,
    pub mode: Mode,
    pub name: String,
}

fn invalid(error: snow::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

fn builder<'a>(
    mode: Mode,
    prologue: &'a [u8],
    identity: &'a Identity,
    psk: &'a [u8; 32],
) -> io::Result<Builder<'a>> {
    let pattern = match mode {
        Mode::Attach | Mode::Auto => ATTACH,
        Mode::Pair => PAIR,
    };
    let builder = Builder::new(pattern.parse().map_err(invalid)?)
        .prologue(prologue)
        .and_then(|b| b.local_private_key(&identity.private))
        .map_err(invalid)?;
    match mode {
        Mode::Attach | Mode::Auto => Ok(builder),
        Mode::Pair => builder.psk(0, psk).map_err(invalid),
    }
}

fn secret(code: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update("naive pairing code\0")
        .chain_update(normalize(code))
        .finalize()
        .into()
}

fn prologue(mode: Mode) -> [u8; 7] {
    let mut bytes = [mode as u8; 7];
    bytes[..6].copy_from_slice(MAGIC);
    bytes
}

async fn write(out: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> io::Result<()> {
    let len = u16::try_from(bytes.len()).map_err(io::Error::other)?;
    let mut frame = Vec::with_capacity(bytes.len() + 2);
    frame.extend_from_slice(&len.to_be_bytes());
    frame.extend_from_slice(bytes);
    out.write_all(&frame).await?;
    out.flush().await
}

/// None at the end of the stream.
async fn read(input: &mut (impl AsyncRead + Unpin)) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0; 2];
    if input.read(&mut len[..1]).await? == 0 {
        return Ok(None);
    }
    input.read_exact(&mut len[1..]).await?;
    let mut bytes = vec![0; u16::from_be_bytes(len).into()];
    input.read_exact(&mut bytes).await?;
    Ok(Some(bytes))
}

async fn say(
    state: &mut HandshakeState,
    net: &mut (impl AsyncWrite + Unpin),
    payload: &[u8],
) -> io::Result<()> {
    let mut buffer = vec![0; payload.len() + 256];
    let len = state.write_message(payload, &mut buffer).map_err(invalid)?;
    write(net, &buffer[..len]).await
}

async fn hear(
    state: &mut HandshakeState,
    net: &mut (impl AsyncRead + Unpin),
) -> io::Result<Vec<u8>> {
    let message = read(net)
        .await?
        .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
    let mut payload = vec![0; message.len()];
    let len = state
        .read_message(&message, &mut payload)
        .map_err(invalid)?;
    payload.truncate(len);
    Ok(payload)
}

fn finish(state: HandshakeState) -> io::Result<Tunnel> {
    let tunnel = Tunnel {
        state: state.into_stateless_transport_mode().map_err(invalid)?,
        sent: 0,
        received: 0,
    };
    Ok(tunnel)
}

/// Whom the client wants to reach.
pub enum Expect<'a> {
    Auto,
    Code(&'a str),
    Key(&'a [u8]),
}

/// Start a connection. The host still has to answer with a greeting.
pub async fn initiate(
    net: &mut (impl AsyncRead + AsyncWrite + Unpin),
    identity: &Identity,
    expect: Expect<'_>,
    name: &str,
) -> io::Result<Peer> {
    let (mode, psk) = match expect {
        Expect::Auto => (Mode::Auto, [0; 32]),
        Expect::Code(code) => (Mode::Pair, secret(code)),
        Expect::Key(_) => (Mode::Attach, [0; 32]),
    };
    let prologue = prologue(mode);
    let mut state = builder(mode, &prologue, identity, &psk)?
        .build_initiator()
        .map_err(invalid)?;
    net.write_all(&prologue).await?;
    say(&mut state, net, &[]).await?;
    let proof = hear(&mut state, net).await?;
    let key = Identity::verify(state.get_remote_static(), &proof)?;
    if let Expect::Key(expected) = expect
        && key != expected
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Another computer answered. If Naive was reinstalled there, pair it again",
        ));
    }
    let greeting = Greeting {
        name: name.into(),
        refused: None,
    };
    say(
        &mut state,
        net,
        &serde_json::to_vec(&(identity.proof(), greeting))?,
    )
    .await?;
    let mut tunnel = finish(state)?;
    let greeting: Greeting = tunnel.receive(net).await?;
    if let Some(reason) = greeting.refused {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, reason));
    }
    Ok(Peer {
        tunnel,
        key,
        mode,
        name: greeting.name,
    })
}

/// Find out who is calling. The caller decides whether to let them in.
pub async fn respond(
    net: &mut (impl AsyncRead + AsyncWrite + Unpin),
    identity: &Identity,
    code: Option<&str>,
) -> io::Result<Peer> {
    let mut start = [0; 7];
    net.read_exact(&mut start).await?;
    let mode = [Mode::Attach, Mode::Pair, Mode::Auto]
        .into_iter()
        .find(|mode| start == prologue(*mode))
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    let psk = match (mode, code) {
        (Mode::Pair, None) => return Err(io::ErrorKind::PermissionDenied.into()),
        (_, code) => secret(code.unwrap_or_default()),
    };
    let mut state = builder(mode, &start, identity, &psk)?
        .build_responder()
        .map_err(invalid)?;
    hear(&mut state, net).await?;
    say(&mut state, net, &identity.proof()).await?;
    let (proof, greeting): (Vec<u8>, Greeting) =
        serde_json::from_slice(&hear(&mut state, net).await?)?;
    let key = Identity::verify(state.get_remote_static(), &proof)?;
    let tunnel = finish(state)?;
    Ok(Peer {
        tunnel,
        key,
        mode,
        name: greeting.name,
    })
}

fn seal(state: &StatelessTransportState, nonce: u64, bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut sealed = vec![0; bytes.len() + TAG];
    let len = state
        .write_message(nonce, bytes, &mut sealed)
        .map_err(invalid)?;
    sealed.truncate(len);
    Ok(sealed)
}

fn open(state: &StatelessTransportState, nonce: u64, sealed: &[u8]) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; sealed.len()];
    let len = state
        .read_message(nonce, sealed, &mut bytes)
        .map_err(invalid)?;
    bytes.truncate(len);
    Ok(bytes)
}

async fn drain<T>(
    remaining: impl Future<Output = io::Result<T>>,
    progress: &Notify,
) -> io::Result<T> {
    tokio::pin!(remaining);
    loop {
        tokio::select! {
            result = &mut remaining => return result,
            _ = progress.notified() => {}
            _ = tokio::time::sleep(SILENCE) => return Err(io::ErrorKind::TimedOut.into()),
        }
    }
}

impl Tunnel {
    pub async fn send(
        &mut self,
        net: &mut (impl AsyncWrite + Unpin),
        value: &impl Serialize,
    ) -> io::Result<()> {
        let sealed = seal(&self.state, self.sent, &serde_json::to_vec(value)?)?;
        self.sent += 1;
        write(net, &sealed).await
    }

    async fn receive<T: DeserializeOwned>(
        &mut self,
        net: &mut (impl AsyncRead + Unpin),
    ) -> io::Result<T> {
        let sealed = read(net)
            .await?
            .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
        let bytes = open(&self.state, self.received, &sealed)?;
        self.received += 1;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// After a half-close, allow SILENCE between data frames. Heartbeats do not extend the drain.
    /// If the workspace rejects input, drain the peer for up to SILENCE to avoid a TCP reset.
    pub async fn carry(
        self,
        net: impl AsyncRead + AsyncWrite,
        local: impl AsyncRead + AsyncWrite,
    ) -> io::Result<()> {
        let Self {
            state,
            mut sent,
            mut received,
        } = self;
        let (mut net_in, mut net_out) = split(net);
        let (mut local_in, mut local_out) = split(local);
        let progress = Notify::new();
        let outgoing = async {
            let mut buffer = vec![0; CHUNK];
            loop {
                let len = match timeout(BEAT, local_in.read(&mut buffer)).await {
                    Ok(len) => match len? {
                        0 => break,
                        len => len,
                    },
                    Err(_) => 0,
                };
                write(&mut net_out, &seal(&state, sent, &buffer[..len])?).await?;
                sent += 1;
                if len > 0 {
                    progress.notify_one();
                }
            }
            net_out.shutdown().await
        };
        tokio::pin!(outgoing);
        let (failure, remaining) = {
            let incoming = async {
                loop {
                    let Ok(frame) = timeout(SILENCE, read(&mut net_in)).await else {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "The other computer stopped answering",
                        ));
                    };
                    let Some(frame) = frame? else {
                        return Ok(local_out.shutdown().await.err());
                    };
                    let bytes = open(&state, received, &frame)?;
                    received += 1;
                    if !bytes.is_empty() {
                        if let Err(error) = local_out.write_all(&bytes).await {
                            return Ok(Some(error));
                        }
                        if let Err(error) = local_out.flush().await {
                            return Ok(Some(error));
                        }
                        progress.notify_one();
                    }
                }
            };
            tokio::pin!(incoming);
            tokio::select! {
                result = &mut outgoing => {
                    result?;
                    (drain(incoming, &progress).await?, None)
                }
                result = &mut incoming => (result?, Some(outgoing)),
            }
        };
        let finish = async {
            match remaining {
                Some(output) => drain(output, &progress).await,
                None => Ok(()),
            }
        };
        if let Some(error) = failure {
            let discard = async { while let Ok(Some(_)) = read(&mut net_in).await {} };
            let _ = tokio::join!(finish, timeout(SILENCE, discard));
            return Err(error);
        }
        finish.await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    async fn meet(
        expect: Expect<'_>,
        code: Option<&str>,
        host: &Identity,
    ) -> (io::Result<Peer>, io::Result<Peer>) {
        let guest = Identity::generate().unwrap();
        let (mut near, mut far) = duplex(1 << 16);
        let public = &guest.public();
        let answer = async move {
            let mut peer = respond(&mut far, host, code).await?;
            assert_eq!(&peer.key, public);
            let greeting = Greeting {
                name: "work".into(),
                refused: None,
            };
            peer.tunnel.send(&mut far, &greeting).await?;
            Ok(peer)
        };
        let guest = &guest;
        let call = async move { initiate(&mut near, guest, expect, "laptop").await };
        tokio::join!(call, answer)
    }

    #[tokio::test]
    async fn only_the_right_code_or_key_connects() {
        let host = Identity::generate().unwrap();
        let (call, answer) = meet(Expect::Code("ab-1o"), Some("AB10"), &host).await;
        assert_eq!(call.unwrap().key, host.public());
        let guest = answer.unwrap();
        assert_eq!((guest.mode, guest.name.as_str()), (Mode::Pair, "laptop"));

        for code in [Some("AB11"), None] {
            let (call, answer) = meet(Expect::Code("AB10"), code, &host).await;
            assert!(call.is_err() && answer.is_err());
        }

        let (call, answer) = meet(Expect::Key(&host.public()), None, &host).await;
        assert_eq!(call.unwrap().name, "work");
        assert_eq!(answer.unwrap().mode, Mode::Attach);

        let other = Identity::generate().unwrap();
        let (call, answer) = meet(Expect::Key(&other.public()), None, &host).await;
        let error = call.err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(answer.is_err());
    }

    async fn pair() -> (Tunnel, Tunnel) {
        let host = Identity::generate().unwrap();
        let (call, answer) = meet(Expect::Key(&host.public()), None, &host).await;
        (call.unwrap().tunnel, answer.unwrap().tunnel)
    }

    #[tokio::test(start_paused = true)]
    async fn half_close_drains_a_delayed_reply() {
        let (near, far) = pair().await;
        let (net_a, net_b) = duplex(1024);
        let (mut left, left_end) = duplex(64);
        let (mut right, right_end) = duplex(64);
        let a = tokio::spawn(near.carry(net_a, left_end));
        let b = tokio::spawn(far.carry(net_b, right_end));
        left.shutdown().await.unwrap();
        assert_eq!(right.read(&mut [0]).await.unwrap(), 0);
        tokio::time::sleep(Duration::from_secs(2)).await;
        right.write_all(b"reply").await.unwrap();
        right.shutdown().await.unwrap();
        let mut bytes = Vec::new();
        left.read_to_end(&mut bytes).await.unwrap();
        assert_eq!(bytes, b"reply");
        a.await.unwrap().unwrap();
        b.await.unwrap().unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn rejected_input_does_not_drop_a_buffered_farewell() {
        let (near, far) = pair().await;
        let (mut net, wire) = duplex(64);
        let (local, mut workspace) = duplex(CHUNK * 2);
        let mut message = vec![b'x'; CHUNK];
        message.extend_from_slice(b"Bye");
        workspace.write_all(&message).await.unwrap();
        drop(workspace);
        write(
            &mut net,
            &seal(&near.state, near.sent, b"late input").unwrap(),
        )
        .await
        .unwrap();
        let task = tokio::spawn(far.carry(wire, local));
        let more = seal(&near.state, near.sent + 1, &[7; 128]).unwrap();
        timeout(SILENCE / 2, write(&mut net, &more))
            .await
            .unwrap()
            .unwrap();
        let mut received = Vec::new();
        let mut nonce = near.received;
        while let Some(frame) = read(&mut net).await.unwrap() {
            received.extend(open(&near.state, nonce, &frame).unwrap());
            nonce += 1;
        }
        assert_eq!(received.len(), message.len());
        assert_eq!(received, message);
        assert_eq!(
            task.await.unwrap().unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }

    #[tokio::test]
    async fn tcp_preserves_the_farewell_while_the_peer_is_still_sending() {
        use tokio::net::{TcpListener, TcpSocket};

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socket = TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(16 * 1024).unwrap();
        let (client, server) = tokio::join!(
            socket.connect(listener.local_addr().unwrap()),
            listener.accept()
        );
        let mut client = client.unwrap();
        let (server, _) = server.unwrap();
        let (near, far) = pair().await;
        let mut message = vec![b'x'; 100_000];
        message.extend_from_slice(b"Bye");
        let (local, mut workspace) = duplex(message.len());
        workspace.write_all(&message).await.unwrap();
        drop(workspace);
        for nonce in near.sent..near.sent + 4 {
            write(&mut client, &seal(&near.state, nonce, &[1; CHUNK]).unwrap())
                .await
                .unwrap();
        }
        let task = tokio::spawn(far.carry(server, local));
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut received = Vec::new();
        let mut nonce = near.received;
        while let Some(frame) = read(&mut client).await.unwrap() {
            received.extend(open(&near.state, nonce, &frame).unwrap());
            nonce += 1;
        }
        assert_eq!(received.len(), message.len());
        assert_eq!(received, message);
        assert!(!task.is_finished());
        client.shutdown().await.unwrap();
        let result = timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    }

    #[tokio::test(start_paused = true)]
    async fn late_input_is_drained_even_after_output_eof() {
        let (near, far) = pair().await;
        let (mut net, wire) = duplex(64);
        let (local, workspace) = duplex(64);
        drop(workspace);
        let task = tokio::spawn(far.carry(wire, local));
        assert!(read(&mut net).await.unwrap().is_none());
        for nonce in near.sent..near.sent + 3 {
            write(&mut net, &seal(&near.state, nonce, &[2; 128]).unwrap())
                .await
                .unwrap();
        }
        net.shutdown().await.unwrap();
        assert_eq!(
            task.await.unwrap().unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }

    #[tokio::test(start_paused = true)]
    async fn drain_timeout_tracks_data_progress() {
        let (near, far) = pair().await;
        let (mut net, wire) = duplex(1024);
        let (local, mut workspace) = duplex(64);
        let task = tokio::spawn(far.carry(wire, local));
        net.shutdown().await.unwrap();
        assert_eq!(workspace.read(&mut [0]).await.unwrap(), 0);
        for _ in 0..3 {
            tokio::time::sleep(SILENCE / 2).await;
            workspace.write_all(b"x").await.unwrap();
        }
        workspace.shutdown().await.unwrap();
        task.await.unwrap().unwrap();
        let mut received = Vec::new();
        let mut nonce = near.received;
        while let Some(frame) = read(&mut net).await.unwrap() {
            received.extend(open(&near.state, nonce, &frame).unwrap());
            nonce += 1;
        }
        assert_eq!(received, b"xxx");
    }

    #[tokio::test(start_paused = true)]
    async fn local_write_failure_ends_the_tunnel() {
        let (near, far) = pair().await;
        let (mut net, wire) = duplex(1024);
        let (local, closed) = duplex(64);
        drop(closed);
        write(&mut net, &seal(&near.state, near.sent, b"data").unwrap())
            .await
            .unwrap();
        let start = tokio::time::Instant::now();
        let error = far.carry(wire, local).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(start.elapsed(), SILENCE);
    }

    #[tokio::test]
    async fn bytes_cross_encrypted_and_in_order() {
        let (near, far) = pair().await;
        let (net_a, wire_a) = duplex(1 << 10);
        let (net_b, wire_b) = duplex(1 << 10);
        let (mut left, left_end) = duplex(1 << 10);
        let (mut right, right_end) = duplex(1 << 10);
        tokio::spawn(near.carry(net_a, left_end));
        tokio::spawn(far.carry(net_b, right_end));
        let (mut a_in, mut a_out) = split(wire_a);
        let (mut b_in, mut b_out) = split(wire_b);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            let mut buffer = [0; 512];
            while let Ok(len @ 1..) = a_in.read(&mut buffer).await {
                log.lock().unwrap().extend_from_slice(&buffer[..len]);
                b_out.write_all(&buffer[..len]).await.unwrap();
            }
            let _ = b_out.shutdown().await;
        });
        tokio::spawn(async move { tokio::io::copy(&mut b_in, &mut a_out).await });

        let text = "secret ".repeat(20_000);
        let send = async {
            left.write_all(text.as_bytes()).await.unwrap();
            left.shutdown().await.unwrap();
        };
        let mut arrived = String::new();
        let (_, result) = tokio::join!(send, right.read_to_string(&mut arrived));
        result.unwrap();
        assert!(arrived == text);
        let seen = seen.lock().unwrap();
        assert!(!seen.windows(6).any(|bytes| bytes == b"secret"));
    }

    #[tokio::test(start_paused = true)]
    async fn idle_connections_stay_and_silent_ones_end() {
        let (near, far) = pair().await;
        let (net_a, net_b) = duplex(1 << 10);
        let (_left, left_end) = duplex(64);
        let (_right, right_end) = duplex(64);
        let both = async {
            tokio::select! {
                _ = near.carry(net_a, left_end) => {}
                _ = far.carry(net_b, right_end) => {}
            }
        };
        assert!(timeout(SILENCE * 10, both).await.is_err());

        let (near, _far) = pair().await;
        let (net, _silent) = duplex(1 << 10);
        let (_left, left_end) = duplex(64);
        let error = near.carry(net, left_end).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[tokio::test]
    async fn altered_bytes_end_the_connection() {
        let (near, far) = pair().await;
        let mut frame = seal(&near.state, near.sent, b"hello").unwrap();
        frame[0] ^= 1;
        assert!(open(&far.state, far.received, &frame).is_err());
    }
}
