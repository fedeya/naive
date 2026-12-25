//! Datagrams for plugins. One socket sends to any peer and hears from any.
use std::net::SocketAddr;

use naive_client::UdpSpec;
use tokio::net::{UdpSocket, lookup_host};

use super::*;

/// More than any datagram holds, so none arrives cut.
const DATAGRAM: usize = 64 << 10;

/// Returns why the socket failed. A datagram that fails is only reported.
pub(super) async fn run(id: u64, spec: UdpSpec, wires: Wires, reports: &Reports) -> Option<String> {
    let (socket, bound) = match open(&spec).await {
        Ok(opened) => opened,
        Err(error) => {
            let address = NetAddress::Inet(spec.host, spec.port);
            return Some(format!("{address} · {error}"));
        }
    };
    let report = |event| reports.send((id, Report::Event(event)));
    let address = NetAddress::Inet(bound.ip().to_string(), bound.port());
    let _ = report(NetEvent::Opened(address)).await;
    let Wires {
        mut stopped,
        mut writes,
        queued,
        ..
    } = wires;
    let mut buffer = vec![0; DATAGRAM];
    let mut deadline = pin!(sleep(GRACE));
    let mut closing = false;
    loop {
        tokio::select! {
            received = socket.recv_from(&mut buffer), if !closing => match received {
                Ok((size, peer)) => {
                    let data = buffer[..size].to_vec();
                    let datagram = NetEvent::Datagram(data, peer.ip().to_string(), peer.port());
                    let _ = report(datagram).await;
                }
                // A broken socket would fail again at once.
                Err(error) => {
                    let _ = report(NetEvent::Failed(error.to_string())).await;
                    sleep(Duration::from_millis(100)).await;
                }
            },
            outgoing = writes.recv() => {
                // Nothing is left once the plugin closed the socket and all was sent.
                let (data, peer) = outgoing?;
                queued.fetch_sub(data.len(), Ordering::Relaxed);
                let Some((host, port)) = peer else { continue };
                // A name that never resolves must not hold the others back.
                let sent = timeout(GRACE, send(&socket, bound, &data, &host, port))
                    .await
                    .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()));
                if let Err(error) = sent {
                    let peer = NetAddress::Inet(host, port);
                    let _ = report(NetEvent::Failed(format!("{peer} · {error}"))).await;
                }
            }
            stop = &mut stopped, if !closing => match stop {
                Ok(Stop::Close) => {
                    closing = true;
                    deadline.as_mut().reset(tokio::time::Instant::now() + GRACE);
                }
                Ok(Stop::Fail(reason)) => return Some(reason),
                Err(_) => return None,
            },
            () = &mut deadline, if closing => return Some("Timed out while closing".into()),
        }
    }
}

async fn open(spec: &UdpSpec) -> io::Result<(UdpSocket, SocketAddr)> {
    let socket = UdpSocket::bind((spec.host.as_str(), spec.port)).await?;
    socket.set_broadcast(spec.broadcast)?;
    let bound = socket.local_addr()?;
    Ok((socket, bound))
}

async fn send(
    socket: &UdpSocket,
    bound: SocketAddr,
    data: &[u8],
    host: &str,
    port: u16,
) -> io::Result<()> {
    // A name can have both kinds of address. This socket reaches only its own.
    let peer = lookup_host((host, port))
        .await?
        .find(|peer| peer.is_ipv4() == bound.is_ipv4())
        .ok_or_else(|| io::Error::other("No address that this socket can reach"))?;
    socket.send_to(data, peer).await.map(drop)
}
