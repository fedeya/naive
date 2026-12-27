use super::{super::link::Blocks, *};
use naive_backend::ImageHeader;
use naive_client::{ItemInfo, ItemSnapshot, ItemStatus, RequestAction, Uuid};
use serde_json::json;
use tokio::io::{AsyncRead, AsyncReadExt, duplex};

const A: Uuid = Uuid::from_u128(1);
const B: Uuid = Uuid::from_u128(2);

fn approval() -> Change {
    Change::Requested(naive_client::Request {
        id: "ask".into(),
        kind: "approval".into(),
        title: "Approval".into(),
        description: "Continue?".into(),
        actions: vec![RequestAction {
            id: "yes".into(),
            label: "Yes".into(),
            detail: None,
        }],
        data: Value::Null,
        responding: false,
    })
}

fn header(key: &str, png: usize, source: usize) -> Box<ImageHeader> {
    serde_json::from_value(json!({
        "key":key,"original":[1,1],"dimensions":[1,1],"size":[1,1],
        "rgba":"AAAAAA==","png":png,"source":source
    }))
    .unwrap()
}

fn event(session: Uuid, change: Change) -> Encoded {
    let run = RunId::session(Slots::default().id(session));
    encode(&Reply::Agent(session, AgentEvent::turn(run, change)))
}

fn item(key: &str) -> Change {
    let mut info = ItemInfo::message(ItemStatus::Completed);
    info.data = json!({"thumbnail":{"graphic":key}}).into();
    Change::Item(ItemSnapshot {
        id: "picture".into(),
        info,
        text: None,
    })
}

async fn frame(input: &mut (impl AsyncRead + Unpin)) -> Reply {
    protocol::receive(input, protocol::AGENTS)
        .await
        .unwrap()
        .unwrap()
}

fn turn(reply: Reply) -> (Uuid, Change) {
    let Reply::Agent(session, AgentEvent::Turn { change, .. }) = reply else {
        panic!("unexpected reply {reply:?}")
    };
    (session, change)
}

#[tokio::test]
async fn an_approval_can_pass_an_unanswered_cache_check() {
    let key = "delayed-check";
    header(key, 4, 0)
        .receive(&mut b"AAAA".as_slice())
        .await
        .unwrap();
    let (out, mut peer) = duplex(4096);
    let (tx, rx) = mpsc::channel(4);
    let (answer, answers) = mpsc::channel(1);
    tx.try_send(event(A, item(key))).unwrap();
    let mut writer = std::pin::pin!(write(out, rx, answers));
    tokio::select! {
        biased;
        () = &mut writer => panic!("writer stopped before the cache answer"),
        () = std::future::ready(()) => {}
    }
    assert!(matches!(frame(&mut peer).await, Reply::CheckImages(keys) if keys == [key]));
    tx.try_send(event(A, Change::Notice("after".into())))
        .unwrap();
    tx.try_send(event(B, approval())).unwrap();
    drop(tx);
    tokio::select! {
        biased;
        () = &mut writer => panic!("writer stopped before the cache answer"),
        () = std::future::ready(()) => {}
    }
    tokio::select! {
        biased;
        reply = frame(&mut peer) => assert_eq!(turn(reply), (B, approval())),
        () = std::future::ready(()) => panic!("approval blocked by cache check")
    }
    answer.try_send(vec![key.into()]).unwrap();
    writer.await;
    assert_eq!(turn(frame(&mut peer).await), (A, item(key)));
    assert_eq!(
        turn(frame(&mut peer).await),
        (A, Change::Notice("after".into()))
    );
    assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
}

#[tokio::test]
async fn a_late_approval_passes_a_cold_transfer_and_data_progresses_under_load() {
    let key = "cold-transfer";
    let png = vec![b'A'; 4 * BLOCK + 4];
    header(key, png.len(), 0)
        .receive(&mut png.as_slice())
        .await
        .unwrap();
    let (out, mut peer) = duplex(1024);
    let (tx, rx) = mpsc::channel(64);
    let (answer, answers) = mpsc::channel(1);
    tx.try_send(event(A, item(key))).unwrap();
    let task = tokio::spawn(write(out, rx, answers));
    assert!(matches!(frame(&mut peer).await, Reply::CheckImages(keys) if keys == [key]));
    answer.send(Vec::new()).await.unwrap();
    let Reply::LiveImage(A, header) = frame(&mut peer).await else {
        panic!("missing transfer")
    };
    let mut prefix = [0; 512];
    peer.read_exact(&mut prefix).await.unwrap();
    assert_eq!(&prefix[4..], &png[..508]);
    tx.try_send(event(A, Change::Notice("after".into())))
        .unwrap();
    tx.try_send(event(B, approval())).unwrap();
    let notice = |i: usize| Change::Notice(i.to_string());
    for i in 1..=5 * BURST {
        tx.try_send(event(B, notice(i))).unwrap();
    }
    drop(tx);
    let mut seen = Vec::new();
    header
        .receive_with(Blocks {
            input: &mut prefix.as_slice().chain(&mut peer),
            session: A,
            deliver: |reply| {
                seen.push(turn(reply));
                std::future::ready(())
            },
        })
        .await
        .unwrap();
    assert_eq!(seen.len(), 4 * BURST);
    assert_eq!(seen[0], (B, approval()));
    for (i, actual) in seen.into_iter().enumerate().skip(1) {
        assert_eq!(actual, (B, notice(i)));
    }
    assert_eq!(naive_backend::graphic(key).unwrap().png.as_bytes(), png);
    assert_eq!(turn(frame(&mut peer).await), (A, item(key)));
    assert_eq!(
        turn(frame(&mut peer).await),
        (A, Change::Notice("after".into()))
    );
    for i in 4 * BURST..=5 * BURST {
        assert_eq!(turn(frame(&mut peer).await), (B, notice(i)));
    }
    task.await.unwrap();
    assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
}

#[tokio::test]
async fn timed_completions_follow_their_own_session_during_a_transfer() {
    let key = "timed-transfer";
    let png = vec![b'A'; BLOCK + 4];
    header(key, png.len(), 0)
        .receive(&mut png.as_slice())
        .await
        .unwrap();
    let (out, mut peer) = duplex(1024);
    let (tx, rx) = mpsc::channel(4);
    let (answer, answers) = mpsc::channel(1);
    let task = tokio::spawn(write(out, rx, answers));
    tx.try_send(event(A, item(key))).unwrap();
    assert!(matches!(frame(&mut peer).await, Reply::CheckImages(keys) if keys == [key]));
    answer.send(Vec::new()).await.unwrap();
    let Reply::LiveImage(A, header) = frame(&mut peer).await else {
        panic!("missing transfer")
    };
    let mut prefix = [0; 8];
    peer.read_exact(&mut prefix).await.unwrap();
    let finish = |session, duration_ms| {
        encode(&Reply::Agent(
            session,
            AgentEvent::Turn {
                run: RunId::session(Slots::default().id(session)),
                change: Change::Finished(Outcome::Completed),
                duration_ms: Some(duration_ms),
            },
        ))
    };
    tx.try_send(finish(A, 154000)).unwrap();
    tx.try_send(event(B, Change::Notice("before".into())))
        .unwrap();
    tx.try_send(finish(B, 0)).unwrap();
    drop(tx);
    let mut seen = Vec::new();
    header
        .receive_with(Blocks {
            input: &mut prefix.as_slice().chain(&mut peer),
            session: A,
            deliver: |reply| {
                seen.push(reply);
                std::future::ready(())
            },
        })
        .await
        .unwrap();
    let mut seen = seen.into_iter();
    assert_eq!(
        turn(seen.next().unwrap()),
        (B, Change::Notice("before".into()))
    );
    assert!(matches!(
        seen.next(),
        Some(Reply::Agent(
            B,
            AgentEvent::Turn {
                change: Change::Finished(Outcome::Completed),
                duration_ms: Some(0),
                ..
            }
        ))
    ));
    assert!(seen.next().is_none());
    assert_eq!(turn(frame(&mut peer).await), (A, item(key)));
    assert!(matches!(
        frame(&mut peer).await,
        Reply::Agent(
            A,
            AgentEvent::Turn {
                change: Change::Finished(Outcome::Completed),
                duration_ms: Some(154000),
                ..
            }
        )
    ));
    task.await.unwrap();
    assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
}

#[tokio::test]
async fn lookahead_stops_at_global_barriers_and_preserves_blocked_sessions() {
    let (tx, incoming) = mpsc::channel(32);
    let mut queue = Queue {
        incoming,
        held: VecDeque::new(),
    };
    let mut image = event(B, approval());
    image.images.push("another".into());
    tx.try_send(image).unwrap();
    tx.try_send(event(B, approval())).unwrap();
    tx.try_send(event(Uuid::nil(), approval())).unwrap();
    tx.try_send(encode(&Reply::Disconnected("p".into(), "gone".into())))
        .unwrap();
    tx.try_send(event(Uuid::nil(), approval())).unwrap();
    assert_eq!(
        queue.control(A, false).await.unwrap().session,
        Some(Uuid::nil())
    );
    assert!(queue.control(A, false).await.is_none());
    assert_eq!(queue.held.len(), 3);
    assert_eq!(queue.incoming.len(), 1);
    assert_eq!(queue.next().await.unwrap().images, ["another"]);
    assert_eq!(queue.control(A, false).await.unwrap().session, Some(B));
    assert!(queue.next().await.unwrap().session.is_none());
    queue.next().await.unwrap();
    for _ in 0..=LOOKAHEAD {
        tx.try_send(event(A, approval())).unwrap();
    }
    assert!(queue.control(A, false).await.is_none());
    assert_eq!(queue.held.len(), LOOKAHEAD);
    assert_eq!(queue.incoming.len(), 1);
}

#[tokio::test]
async fn the_byte_limit_stops_lookahead_before_the_reply_limit() {
    let (tx, incoming) = mpsc::channel(2);
    let mut queue = Queue {
        incoming,
        held: VecDeque::new(),
    };
    tx.try_send(event(B, Change::Notice("x".repeat(LOOKAHEAD_BYTES))))
        .unwrap();
    tx.try_send(event(Uuid::nil(), approval())).unwrap();
    assert!(queue.control(A, false).await.is_none());
    assert_eq!(queue.incoming.len(), 1);
    assert_eq!(queue.next().await.unwrap().session, Some(B));
    assert_eq!(queue.next().await.unwrap().session, Some(Uuid::nil()));
}

async fn receive(key: &str, png: usize, source: usize, mut input: &[u8]) -> io::Result<()> {
    header(key, png, source)
        .receive_with(Blocks {
            session: A,
            input: &mut input,
            deliver: |_| std::future::ready(()),
        })
        .await
}

#[tokio::test]
async fn incomplete_or_invalid_images_never_install() {
    use io::ErrorKind::{InvalidData, UnexpectedEof};
    let key = "invalid-transfer";
    for (png, source, wire, kind) in [
        (0, 0, &[][..], InvalidData),
        ((32 << 20) + 1, 0, &[], InvalidData),
        (4, (16 << 20) + 1, &[], InvalidData),
        (4, 0, b"\0\0", UnexpectedEof),
        (4, 0, b"\0\0\0\x04AAA", UnexpectedEof),
        (4, 0, b"\0\0\0\x03AAA", InvalidData),
        (4, 0, b"\0\0\0\x05AAAAA", InvalidData),
        (4, 0, b"\0\0\0\x04AA!A", InvalidData),
        (4, 1, b"\0\0\0\x04AAAA", UnexpectedEof),
        (4, 1, b"\0\0\0\x04AAAA\0\0\0\x01x", InvalidData),
        (4, 0, b"\0\0\0\0\0\0", UnexpectedEof),
    ] {
        assert_eq!(
            receive(key, png, source, wire).await.unwrap_err().kind(),
            kind
        );
        assert_eq!(naive_backend::image_cached(key), (false, false));
    }
}

#[tokio::test]
async fn a_source_follows_an_exact_block_without_consuming_the_next_reply() {
    let key = "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85";
    let mut wire = Vec::new();
    wire.write_u32(BLOCK as u32).await.unwrap();
    wire.resize(BLOCK + 4, b'B');
    wire.write_u32(3).await.unwrap();
    wire.extend_from_slice(b"abc");
    protocol::send(&mut wire, &Reply::Ready).await.unwrap();
    let mut input = wire.as_slice();
    header(key, BLOCK, 3)
        .receive_with(Blocks {
            input: &mut input,
            session: A,
            deliver: |_| std::future::ready(()),
        })
        .await
        .unwrap();
    assert!(matches!(frame(&mut input).await, Reply::Ready));
    let image = naive_backend::export_image(key).unwrap();
    assert_eq!(image.png.as_bytes(), &wire[4..4 + BLOCK]);
    assert_eq!(image.source.as_deref(), Some(b"abc".as_slice()));
}

#[tokio::test]
async fn rejected_interleaving_cannot_escape_the_image() {
    for invalid in [
        event(A, approval()),
        encode(&Reply::Ready),
        event(B, Change::Notice("x".repeat(CONTROL_LIMIT as usize))),
    ] {
        let mut wire = vec![0; 4];
        protocol::send_encoded(&mut wire, &invalid.json)
            .await
            .unwrap();
        assert_eq!(
            receive("invalid-control", 4, 0, &wire)
                .await
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
    }
    let mut wire = Vec::new();
    for _ in 0..=BURST {
        wire.write_u32(0).await.unwrap();
        protocol::send_encoded(&mut wire, &event(B, approval()).json)
            .await
            .unwrap();
    }
    assert_eq!(
        receive("burst", 4, 0, &wire).await.unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}

#[tokio::test]
async fn disconnect_drops_the_blocked_writer_and_both_queues() {
    let key = "abandoned";
    let png = vec![b'A'; 2 * BLOCK];
    header(key, png.len(), 0)
        .receive(&mut png.as_slice())
        .await
        .unwrap();
    let (out, mut peer) = duplex(1024);
    let (tx, rx) = mpsc::channel(4);
    let (answer, answers) = mpsc::channel(1);
    tx.try_send(event(A, item(key))).unwrap();
    tx.try_send(event(A, approval())).unwrap();
    let task = tokio::spawn(write(out, rx, answers));
    assert!(matches!(frame(&mut peer).await, Reply::CheckImages(_)));
    answer.send(Vec::new()).await.unwrap();
    assert!(matches!(frame(&mut peer).await, Reply::LiveImage(A, _)));
    assert_eq!(peer.read_u32().await.unwrap(), BLOCK as u32);
    tx.try_send(event(B, approval())).unwrap();
    drop(peer);
    task.await.unwrap();
    assert!(tx.is_closed());
    assert!(answer.is_closed());
}
