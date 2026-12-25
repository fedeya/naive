use super::*;
use naive_client::UdpSpec;
use std::os::unix::fs::PermissionsExt;

fn spec(address: NetAddress) -> NetSpec {
    NetSpec {
        address,
        timeout: Duration::from_secs(5),
        tls: false,
        keep_alive: false,
    }
}

fn local(port: u16) -> NetAddress {
    NetAddress::Inet("127.0.0.1".into(), port)
}

async fn next(net: &mut Net) -> (u64, NetEvent) {
    timeout(Duration::from_secs(10), net.next()).await.unwrap()
}

/// Read one socket until it closes. Like Lua, close it once the other side ends.
async fn drain(net: &mut Net, id: u64) -> (Vec<u8>, Option<String>) {
    let mut data = vec![];
    loop {
        match next(net).await {
            (from, NetEvent::Data(more)) if from == id => data.extend(more),
            (from, NetEvent::Ended) => net.apply(NetRequest::Close(from)),
            (from, NetEvent::Closed(reason)) if from == id => return (data, reason),
            _ => {}
        }
    }
}

/// Listen as 1 and connect as 2. Returns the accepted connection.
async fn pair(net: &mut Net, address: NetAddress) -> u64 {
    net.apply(NetRequest::Listen(1, spec(address)));
    let (1, NetEvent::Opened(address)) = next(net).await else {
        panic!("expected a listener")
    };
    net.apply(NetRequest::Connect(2, spec(address)));
    let (mut child, mut open) = (None, false);
    while child.is_none() || !open {
        match next(net).await {
            (1, NetEvent::Accepted(id)) => child = Some(id),
            (2, NetEvent::Opened(_)) => open = true,
            other => panic!("unexpected {other:?}"),
        }
    }
    child.unwrap()
}

#[tokio::test]
async fn both_kinds_of_socket_carry_bytes_and_flush_before_closing() {
    let dir = tempfile::tempdir().unwrap();
    for address in [local(0), NetAddress::Unix(dir.path().join("s"))] {
        let mut net = Net::new();
        let child = pair(&mut net, address).await;
        net.apply(NetRequest::Write(2, b"\0\xff".to_vec()));
        // Nothing arrives until the plugin supplies its handlers.
        let early = timeout(Duration::from_millis(50), net.next()).await;
        assert!(early.is_err());
        net.apply(NetRequest::Read(child));
        assert_eq!(next(&mut net).await, (child, NetEvent::Data(vec![0, 255])));
        let reply = vec![7; 1 << 20];
        net.apply(NetRequest::Write(child, reply.clone()));
        net.apply(NetRequest::Close(child));
        assert_eq!(drain(&mut net, 2).await, (reply, None));
    }
}

#[tokio::test]
async fn a_socket_can_answer_after_the_other_side_ends() {
    let mut net = Net::new();
    net.apply(NetRequest::Listen(1, spec(local(0))));
    let (_, NetEvent::Opened(NetAddress::Inet(_, port))) = next(&mut net).await else {
        panic!()
    };
    let client = tokio::spawn(async move {
        let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        client.write_all(b"question").await.unwrap();
        client.shutdown().await.unwrap();
        let mut answer = String::new();
        client.read_to_string(&mut answer).await.unwrap();
        answer
    });
    let (_, NetEvent::Accepted(child)) = next(&mut net).await else {
        panic!()
    };
    net.apply(NetRequest::Read(child));
    let question = NetEvent::Data(b"question".to_vec());
    assert_eq!(next(&mut net).await, (child, question));
    assert_eq!(next(&mut net).await, (child, NetEvent::Ended));
    net.apply(NetRequest::Write(child, b"answer".to_vec()));
    net.apply(NetRequest::Close(child));
    assert_eq!(next(&mut net).await, (child, NetEvent::Closed(None)));
    assert_eq!(client.await.unwrap(), "answer");
}

#[tokio::test]
async fn a_refused_connection_and_a_busy_port_report_the_address() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let mut net = Net::new();
    net.apply(NetRequest::Listen(1, spec(local(port))));
    let (1, NetEvent::Closed(Some(reason))) = next(&mut net).await else {
        panic!()
    };
    assert!(
        reason.starts_with(&format!("127.0.0.1:{port} · ")),
        "{reason}"
    );
    // Nothing answers on a privileged port, and no other test can take it.
    let port = 1;
    net.apply(NetRequest::Connect(2, spec(local(port))));
    let (2, NetEvent::Closed(Some(reason))) = next(&mut net).await else {
        panic!()
    };
    assert!(
        reason.contains("127.0.0.1:1 · Connection refused"),
        "{reason}"
    );
    assert!(net.live.is_empty());
}

#[tokio::test]
async fn a_socket_file_is_private_replaces_a_dead_one_and_goes_away() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s");
    // A crashed process leaves its file behind.
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    let address = NetAddress::Unix(path.clone());
    let mut net = Net::new();
    net.apply(NetRequest::Listen(1, spec(address.clone())));
    assert_eq!(next(&mut net).await, (1, NetEvent::Opened(address.clone())));
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    // Another workspace must not take over a live one.
    let mut other = Net::new();
    other.apply(NetRequest::Listen(1, spec(address.clone())));
    let (_, NetEvent::Closed(Some(_))) = next(&mut other).await else {
        panic!()
    };
    net.apply(NetRequest::Close(1));
    drain(&mut net, 1).await;
    assert!(!path.exists());
    // Nor may it replace something that is not a socket.
    std::fs::write(&path, "notes").unwrap();
    net.apply(NetRequest::Listen(3, spec(address)));
    drain(&mut net, 3).await;
    assert_eq!(std::fs::read(&path).unwrap(), b"notes");
}

#[tokio::test]
async fn a_peer_that_never_reads_cannot_fill_the_memory() {
    let mut net = Net::new();
    let child = pair(&mut net, local(0)).await;
    for _ in 0..=LIMIT / (1 << 20) + 8 {
        net.apply(NetRequest::Write(2, vec![0; 1 << 20]));
    }
    let (2, NetEvent::Closed(Some(reason))) = next(&mut net).await else {
        panic!()
    };
    assert_eq!(reason, "Write queue full");
    net.apply(NetRequest::Close(child));
    assert_eq!(next(&mut net).await, (child, NetEvent::Closed(None)));
}

#[tokio::test]
async fn only_some_sockets_keep_a_detached_workspace() {
    let mut net = Net::new();
    pair(&mut net, local(0)).await;
    assert!(!net.keep_alive());
    let mut kept = spec(local(0));
    kept.keep_alive = true;
    net.apply(NetRequest::Listen(3, kept));
    assert!(net.keep_alive());
    net.apply(NetRequest::Close(3));
    drain(&mut net, 3).await;
    assert!(!net.keep_alive());
}

fn udp(port: u16) -> UdpSpec {
    UdpSpec {
        host: "127.0.0.1".into(),
        port,
        broadcast: false,
        keep_alive: false,
    }
}

/// Open a UDP socket and return its port.
async fn bound(net: &mut Net, id: u64) -> u16 {
    net.apply(NetRequest::Bind(id, udp(0)));
    match next(net).await {
        (from, NetEvent::Opened(NetAddress::Inet(_, port))) if from == id => port,
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn datagrams_arrive_whole_and_say_who_sent_them() {
    let mut net = Net::new();
    let (one, two) = (bound(&mut net, 1).await, bound(&mut net, 2).await);
    let to = |port: u16| ("127.0.0.1".to_owned(), port);
    net.apply(NetRequest::Send(1, to(two), b"\0\xff".to_vec()));
    let heard = NetEvent::Datagram(vec![0, 255], "127.0.0.1".into(), one);
    assert_eq!(next(&mut net).await, (2, heard));
    // macOS refuses datagrams above 9216 bytes by default.
    let large = vec![7; 9000];
    // A name with both kinds of address must reach this IPv4 socket.
    net.apply(NetRequest::Send(
        2,
        ("localhost".into(), one),
        large.clone(),
    ));
    net.apply(NetRequest::Send(2, to(one), vec![]));
    let from = |data| NetEvent::Datagram(data, "127.0.0.1".into(), two);
    assert_eq!(next(&mut net).await, (1, from(large)));
    assert_eq!(next(&mut net).await, (1, from(vec![])));
}

#[tokio::test]
async fn a_datagram_that_fails_leaves_the_socket_open() {
    let mut net = Net::new();
    let (one, two) = (bound(&mut net, 1).await, bound(&mut net, 2).await);
    let to = |host: &str| (host.to_owned(), two);
    net.apply(NetRequest::Send(1, to("127.0.0.1"), vec![0; 70_000]));
    let (1, NetEvent::Failed(reason)) = next(&mut net).await else {
        panic!()
    };
    assert!(
        reason.starts_with(&format!("127.0.0.1:{two} · ")),
        "{reason}"
    );
    net.apply(NetRequest::Send(1, to("::1"), b"lost".to_vec()));
    let (1, NetEvent::Failed(reason)) = next(&mut net).await else {
        panic!()
    };
    assert_eq!(
        reason,
        format!("[::1]:{two} · No address that this socket can reach")
    );
    net.apply(NetRequest::Send(1, to("127.0.0.1"), b"kept".to_vec()));
    let heard = NetEvent::Datagram(b"kept".to_vec(), "127.0.0.1".into(), one);
    assert_eq!(next(&mut net).await, (2, heard));
}

#[tokio::test]
async fn a_udp_socket_sends_what_is_queued_before_closing() {
    let mut net = Net::new();
    let (_, two) = (bound(&mut net, 1).await, bound(&mut net, 2).await);
    for index in 0..20 {
        let peer = ("127.0.0.1".to_owned(), two);
        net.apply(NetRequest::Send(1, peer, vec![index]));
    }
    net.apply(NetRequest::Close(1));
    net.apply(NetRequest::Send(
        1,
        ("127.0.0.1".into(), two),
        b"late".to_vec(),
    ));
    let (mut heard, mut closed) = (vec![], false);
    while heard.len() < 20 || !closed {
        match next(&mut net).await {
            (2, NetEvent::Datagram(data, ..)) => heard.push(data[0]),
            (1, NetEvent::Closed(None)) => closed = true,
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(heard, (0..20).collect::<Vec<u8>>());
    // The port of a live socket is taken, and the reason names it.
    net.apply(NetRequest::Bind(3, udp(two)));
    let (3, NetEvent::Closed(Some(reason))) = next(&mut net).await else {
        panic!()
    };
    assert!(
        reason.starts_with(&format!("127.0.0.1:{two} · ")),
        "{reason}"
    );
    net.apply(NetRequest::Close(2));
    assert_eq!(next(&mut net).await, (2, NetEvent::Closed(None)));
    assert!(net.live.is_empty());
}

#[tokio::test]
async fn tls_refuses_a_server_that_cannot_prove_who_it_is() {
    // One server answers in plain text and the other never answers.
    let plain = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ports = [
        plain.local_addr().unwrap().port(),
        silent.local_addr().unwrap().port(),
    ];
    let servers = tokio::spawn(async move {
        let (mut client, _) = plain.accept().await.unwrap();
        client.write_all(b"220 plain text\r\n").await.unwrap();
        let _held = silent.accept().await.unwrap();
        sleep(Duration::from_secs(10)).await;
    });
    let mut net = Net::new();
    for (id, port) in [(1, ports[0]), (2, ports[1])] {
        let mut secure = spec(NetAddress::Inet("localhost".into(), port));
        (secure.tls, secure.timeout) = (true, Duration::from_millis(300));
        net.apply(NetRequest::Connect(id, secure));
        net.apply(NetRequest::Write(id, b"secret".to_vec()));
        // It never opens, so nothing the plugin queued leaves in the clear.
        let (from, NetEvent::Closed(Some(reason))) = next(&mut net).await else {
            panic!("expected a failure")
        };
        assert_eq!(from, id);
        assert!(
            reason.starts_with(&format!("localhost:{port} · ")),
            "{reason}"
        );
    }
    servers.abort();
}
