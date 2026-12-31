use super::*;
use naive_client::{Bounds, Change, ItemStatus, LastResult, Outcome, TerminalSplit};
use naive_core::WorkspaceCommand as W;
use naive_runtime::Role;

struct Viewer {
    app: App,
    client: Client,
    requests: mpsc::UnboundedReceiver<Vec<u8>>,
    tui: Tui,
    runtime: Runtime,
}

impl Viewer {
    fn new() -> Self {
        let (client, requests) = Client::new(mpsc::unbounded_channel().0);
        let mut app = App::default();
        app.record_workspace_commands(true);
        Self {
            app,
            client,
            requests,
            tui: Tui::new(mpsc::channel(1).1),
            runtime: config::Source::Bundled
                .load_as(Role::Client)
                .unwrap()
                .runtime,
        }
    }
    fn receive(&mut self, event: E) {
        let msg = self
            .client
            .event(
                &mut self.app,
                &mut self.runtime,
                &mut self.tui,
                event,
                vec![],
            )
            .unwrap();
        self.app.update(msg);
    }
    fn request(&mut self) -> C {
        let bytes = self.requests.try_recv().unwrap();
        let Some(ClientFrame::Request { request, .. }) =
            naive_protocol::frame::decode(&mut bytes.as_slice()).unwrap()
        else {
            panic!()
        };
        request
    }
    fn sync(&mut self) {
        self.client.sync(&mut self.app, &Effect::None).unwrap();
    }
    fn summary(&mut self, daemon: &App) -> SessionId {
        self.client.summary(
            &mut self.app,
            SessionSummary::from_session(daemon.workspace(), daemon.current().unwrap()),
        )
    }
}

fn running() -> (App, RunId) {
    let mut app = App::default();
    app.open("/a".into());
    let id = app.current().unwrap().id;
    let provider = app.backend(id).to_owned();
    enable_steer(&mut app, provider.clone());
    let Effect::Agent(Action::Submit(submit)) = app.submit_shared(id, "start".into(), None) else {
        panic!()
    };
    let run = submit.run;
    app.update(Msg::Agent(AgentEvent::turn(
        run,
        Change::Started(naive_client::ConversationRef {
            provider,
            native_id: "thread".into(),
        }),
    )));
    (app, run)
}

fn enable_steer(app: &mut App, provider: String) {
    app.update(Msg::BackendCapabilities(
        provider,
        naive_client::Capabilities {
            history: true,
            interrupt: true,
            respond: true,
            steer: true,
        },
    ));
}

#[test]
fn busy_summary_prevents_deletion_without_a_subscription() {
    let (daemon, _) = running();
    let mut viewer = Viewer::new();
    let id = viewer.summary(&daemon);
    assert!(viewer.app.sessions()[id.index()].active_turn().is_none());
    assert!(!viewer.app.delete(id));
    viewer.sync();
    assert_eq!(viewer.app.live_sessions().next().unwrap().id, id);
    assert!(viewer.requests.try_recv().is_err());
}

#[test]
fn completion_after_switching_sessions_clears_cached_work() {
    let (mut daemon, run) = running();
    let mut viewer = Viewer::new();
    let id = viewer.summary(&daemon);
    viewer.app.dispatch(Command::Focus(id));
    viewer.sync();
    viewer.client.snapshot(
        &mut viewer.app,
        session_snapshot(daemon.current().unwrap(), &daemon.default_backend),
    );
    assert!(viewer.app.sessions()[id.index()].busy());
    viewer.app.open("/b".into());
    viewer.sync();
    assert!(
        !viewer
            .client
            .subscriptions
            .contains(&daemon.current().unwrap().uuid)
    );
    daemon.update(Msg::Agent(AgentEvent::turn(
        run,
        Change::Finished(Outcome::Completed),
    )));
    viewer.summary(&daemon);
    let old = &viewer.app.sessions()[id.index()];
    assert!(old.advertised.is_none() && !old.busy());
    assert_eq!(old.summary.result, Some(LastResult::Completed));
    assert!(viewer.app.delete(id));
}

#[test]
fn reopening_before_a_snapshot_arrives_starts_a_new_subscription() {
    let (daemon, _) = running();
    let mut viewer = Viewer::new();
    let id = viewer.summary(&daemon);
    viewer.app.dispatch(Command::Focus(id));
    viewer.sync();
    let first = viewer.client.next;
    viewer.app.open("/b".into());
    viewer.sync();
    viewer.app.dispatch(Command::Focus(id));
    viewer.sync();
    let uuid = daemon.current().unwrap().uuid;
    let mut subscriptions = 0;
    while !viewer.requests.is_empty() {
        if matches!(viewer.request(), C::SubscribeSession { session, .. } if session == uuid) {
            subscriptions += 1;
        }
    }
    assert_eq!(subscriptions, 2);
    viewer.receive(E::Reply {
        id: first,
        result: Ok(R::SessionSnapshot(session_snapshot(
            daemon.current().unwrap(),
            &daemon.default_backend,
        ))),
    });
    assert!(viewer.app.current().unwrap().active_turn().is_none());
}

#[test]
fn split_checks_room_before_open_and_closes_a_late_reply() {
    let mut v = Viewer::new();
    v.app.open("/work".into());
    let root = ResourceId::Conversation(v.app.current().unwrap().id);
    let mount = |app: &mut App, width| {
        let layout = app
            .mount_group(
                root,
                "root".into(),
                String::new(),
                None,
                Bounds {
                    width,
                    height: 20,
                    ..Default::default()
                },
                Default::default(),
            )
            .unwrap();
        app.reconcile_focus(std::iter::once(layout));
        layout
    };
    v.app.handles_split = Some(Box::new(|key, _| key == "root"));
    let target = mount(&mut v.app, 20);
    let placement = TerminalPlacement::NewSplit(TerminalSplit {
        target,
        side_by_side: true,
    });
    let open = |v: &mut Viewer| {
        v.client
            .effect(
                &mut v.app,
                &mut v.tui,
                Effect::Terminal(
                    TerminalSpec {
                        host: None,
                        cwd: "/work".into(),
                        argv: vec![],
                    },
                    placement,
                ),
            )
            .unwrap()
    };
    open(&mut v);
    assert!(v.requests.try_recv().is_err());
    assert_eq!(
        v.app.take_notice().as_deref(),
        Some("Not enough space to split this window")
    );
    mount(&mut v.app, 100);
    open(&mut v);
    let C::OpenTerminal { cwd, argv, size } = v.request() else {
        panic!()
    };
    mount(&mut v.app, 20);
    v.receive(E::Reply {
        id: v.client.next,
        result: Ok(R::TerminalOpened(naive_protocol::TerminalSnapshot {
            terminal: Terminal {
                id: 77,
                cwd,
                argv,
                size,
                title: String::new(),
            },
            len: 0,
            next_seq: 0,
            exited: false,
            status: None,
        })),
    });
    assert!(matches!(v.request(), C::CloseTerminal(77)));
    assert!(v.app.terminals().is_empty() && v.client.viewing.is_empty());
}

struct Host {
    hub: Hub,
    runtime: Runtime,
    agents: Agents,
    dir: tempfile::TempDir,
}

impl Host {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut config = config::Source::Bundled.load_as(Role::Daemon).unwrap();
        config.runtime.attach_bridge().unwrap();
        let (agents, _, _) = Agents::local(config.backends, dir.path()).unwrap();
        Self {
            hub: Hub::new(),
            runtime: config.runtime,
            agents,
            dir,
        }
    }
    async fn input(&mut self, app: &mut App, input: Input) {
        self.hub
            .input(input, app, &mut self.runtime, &mut self.agents, None, None)
            .await;
    }
    async fn join(&mut self, app: &mut App, peer: u64) -> mpsc::Receiver<()> {
        let (out, rx) = Outbox::new();
        self.input(app, Input::Join(peer, 0, out, false)).await;
        self.hub.peers[&peer].out.events();
        rx
    }
    fn deliver(&self, peer: u64, viewer: &mut Viewer) {
        for event in self.hub.peers[&peer].out.events() {
            viewer.receive(event);
        }
    }
}

#[tokio::test]
async fn external_turn_reservation_and_release_reach_an_attached_viewer() {
    let mut host = Host::new();
    let mut daemon = App::default();
    daemon.open("/a".into());
    let uuid = daemon.sessions()[0].uuid;
    let reservation = naive_store::reserve_turn(host.dir.path(), uuid).unwrap();
    let store = naive_store::Store::open(host.dir.path()).await.unwrap();
    daemon.locks = Some(Box::new(store.locks()));
    assert!(daemon.has_external_locks());
    let mut viewer = Viewer::new();
    let id = viewer.summary(&daemon);
    let (out, _rx) = Outbox::new();
    host.input(&mut daemon, Input::Join(1, 0, out, false)).await;
    host.deliver(1, &mut viewer);
    assert!(viewer.app.read_only(id));
    assert!(!viewer.app.set_title(id, "blocked".into()));
    drop(reservation);
    host.hub.refresh_ownership(&daemon);
    host.deliver(1, &mut viewer);
    assert!(!daemon.has_external_locks());
    assert!(!host.hub.has_locked());
    assert!(!viewer.app.read_only(id));
    assert!(viewer.app.set_title(id, "editable".into()));
}

#[tokio::test]
async fn switching_unsaved_backends_obeys_the_client_retention_decision() {
    let mut host = Host::new();
    for remember in [false, true] {
        let mut daemon = App::default();
        daemon.open("/work".into());
        let id = daemon.current().unwrap().id;
        daemon
            .change_backend(id, "one".into(), true, Default::default())
            .unwrap();
        daemon
            .workspace_mut()
            .set_option(id, "model".into(), "fast".into());
        let mut viewer = Viewer::new();
        let local = viewer.summary(&daemon);
        viewer
            .app
            .change_backend(local, "two".into(), remember, Default::default())
            .unwrap();
        viewer.sync();
        host.hub
            .request(
                1,
                viewer.request(),
                &mut daemon,
                &mut host.runtime,
                &mut host.agents,
            )
            .unwrap();
        daemon
            .change_backend(id, "one".into(), true, Default::default())
            .unwrap();
        assert_eq!(
            daemon
                .current()
                .unwrap()
                .meta
                .options
                .get("model")
                .map(String::as_str),
            remember.then_some("fast")
        );
    }
}

#[tokio::test]
async fn competing_steers_restore_the_losing_draft_before_new_typing() {
    let (mut daemon, run) = running();
    let mut host = Host::new();
    let uuid = daemon.current().unwrap().uuid;
    let mut a = Viewer::new();
    let mut b = Viewer::new();
    let mut connections = vec![];
    for (peer, v, prompt) in [(1, &mut a, "winner"), (2, &mut b, "loser")] {
        connections.push(host.join(&mut daemon, peer).await);
        host.hub
            .peers
            .get_mut(&peer)
            .unwrap()
            .sessions
            .insert(uuid, 0);
        let id = v.summary(&daemon);
        v.app.dispatch(Command::Focus(id));
        v.client.snapshot(
            &mut v.app,
            session_snapshot(daemon.current().unwrap(), &daemon.default_backend),
        );
        enable_steer(&mut v.app, daemon.backend(run.session).to_owned());
        v.app.edit_draft(id, prompt.into());
        let effect = v.app.dispatch(Command::SubmitDraft(id));
        v.client.effect(&mut v.app, &mut v.tui, effect).unwrap();
        assert!(v.app.sessions()[id.index()].draft.is_empty());
        v.app.edit_draft(id, "new".into());
    }
    for (peer, v) in [(1, &mut a), (2, &mut b)] {
        let request = v.request();
        assert!(matches!(request, C::Steer { .. }));
        host.input(
            &mut daemon,
            Input::Frame(
                peer,
                ClientFrame::Request {
                    id: v.client.next,
                    request,
                },
                vec![],
            ),
        )
        .await;
    }
    host.hub.before(
        &daemon,
        &mut Msg::Agent(AgentEvent::turn(run, Change::Steered(Ok(())))),
    );
    for (peer, v, draft) in [(1, &mut a, "new"), (2, &mut b, "loser\n\nnew")] {
        host.deliver(peer, v);
        let s = &v.app.sessions()[0];
        assert_eq!(s.draft, draft);
        let items = &s.active_turn().unwrap().items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].text, "winner");
        assert_eq!(items[0].info.status, ItemStatus::Completed);
    }
}

#[tokio::test]
async fn a_viewer_that_joins_late_receives_the_elapsed_time_of_the_owner() {
    let (mut daemon, run) = running();
    let mut host = Host::new();
    let uuid = daemon.current().unwrap().uuid;
    let mut viewer = Viewer::new();
    let _connection = host.join(&mut daemon, 1).await;
    let peer = host.hub.peers.get_mut(&1).unwrap();
    peer.sessions.insert(uuid, 0);
    viewer.summary(&daemon);
    let snapshot = session_snapshot(daemon.current().unwrap(), &daemon.default_backend);
    let wire = serde_json::to_vec(&snapshot).unwrap();
    viewer
        .client
        .snapshot(&mut viewer.app, serde_json::from_slice(&wire).unwrap());
    let mut finished = Msg::Agent(AgentEvent::turn(run, Change::Finished(Outcome::Completed)));
    host.hub.before(&daemon, &mut finished);
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    daemon.update(finished);
    host.deliver(1, &mut viewer);
    let turn = viewer.app.sessions()[0].latest().unwrap();
    assert_eq!(
        turn.status,
        naive_client::Status::Finished(Outcome::Completed)
    );
    assert!(turn.duration_ms.is_some());
    assert_eq!(
        turn.duration_ms,
        daemon.current().unwrap().latest().unwrap().duration_ms
    );
}

#[test]
fn prefetch_tracks_and_releases_non_visible_subscriptions() {
    let finished = || {
        let (mut daemon, run) = running();
        daemon.update(Msg::Agent(AgentEvent::turn(
            run,
            Change::Finished(Outcome::Completed),
        )));
        daemon
    };
    let daemon_a = finished();
    let daemon_b = finished();
    let daemon_c = finished();
    let mut viewer = Viewer::new();
    let a = viewer.summary(&daemon_a);
    let b = viewer.summary(&daemon_b);
    let c = viewer.summary(&daemon_c);
    let uuid_a = daemon_a.current().unwrap().uuid;
    let uuid_b = daemon_b.current().unwrap().uuid;
    viewer.app.open("/active".into());
    viewer.sync();
    while viewer.requests.try_recv().is_ok() {}

    viewer.app.open_float(naive_client::Float::new(
        naive_client::Mode::Normal,
        String::new(),
        vec![],
    ));
    viewer.app.set_prefetch(Some(a));
    let effect = viewer.app.dispatch(Command::Prefetch(a));
    viewer.client.sync(&mut viewer.app, &effect).unwrap();
    viewer
        .client
        .effect(&mut viewer.app, &mut viewer.tui, effect)
        .unwrap();
    let reply_a = viewer.client.next;
    assert!(matches!(
        viewer.request(),
        C::SubscribeSession { session, follow: false } if session == uuid_a
    ));
    assert!(viewer.client.subscriptions.contains(&uuid_a));

    viewer.receive(E::Reply {
        id: reply_a,
        result: Ok(R::SessionSnapshot(session_snapshot(
            daemon_a.current().unwrap(),
            &daemon_a.default_backend,
        ))),
    });
    assert!(matches!(
        viewer.request(),
        C::UnsubscribeSession(session) if session == uuid_a
    ));
    assert!(!viewer.client.subscriptions.contains(&uuid_a));

    viewer.app.set_prefetch(Some(b));
    let effect = viewer.app.dispatch(Command::Prefetch(b));
    viewer.client.sync(&mut viewer.app, &effect).unwrap();
    viewer
        .client
        .effect(&mut viewer.app, &mut viewer.tui, effect)
        .unwrap();
    let reply_b = viewer.client.next;
    assert!(matches!(
        viewer.request(),
        C::SubscribeSession { session, follow: false } if session == uuid_b
    ));
    assert!(viewer.client.subscriptions.contains(&uuid_b));

    viewer.app.set_prefetch(Some(c));
    viewer.sync();
    assert!(matches!(
        viewer.request(),
        C::UnsubscribeSession(session) if session == uuid_b
    ));
    assert!(!viewer.client.subscriptions.contains(&uuid_b));
    assert_eq!(viewer.app.prefetch_target(), Some(c));

    viewer.receive(E::Reply {
        id: reply_b,
        result: Ok(R::SessionSnapshot(session_snapshot(
            daemon_b.current().unwrap(),
            &daemon_b.default_backend,
        ))),
    });
    assert!(viewer.requests.try_recv().is_err());
    assert!(viewer.app.sessions()[b.index()].turns.is_empty());
}

#[tokio::test]
async fn pending_write_does_not_hide_the_workspace_farewell() {
    use tokio::io::AsyncWriteExt;

    let (socket, mut server) = tokio::io::duplex(4096);
    for event in [E::Notice("closing".into()), E::Bye("Naive stopped".into())] {
        server
            .write_all(&wire::encode(&event, &[]).unwrap())
            .await
            .unwrap();
    }
    drop(server);
    let (mut client, rx) = Client::new(mpsc::unbounded_channel().0);
    client
        .binary(C::TerminalInput { id: 4, len: 1 }, b"x", None)
        .unwrap();
    let (incoming, mut events) = mpsc::channel(1);
    let delivery = async {
        let Some((0, Incoming::Frame(first, _))) = events.recv().await else {
            panic!("missing notice")
        };
        assert!(matches!(*first, E::Notice(_)));
        client.request(C::Detach, None).unwrap();
        let Some((0, Incoming::Frame(last, _))) = events.recv().await else {
            panic!("missing farewell")
        };
        assert!(matches!(*last, E::Bye(text) if text == "Naive stopped"));
    };
    tokio::select! {
        biased;
        result = stream::drive(socket, 0, &incoming, rx) => panic!("connection ended before delivery: {result:?}"),
        () = delivery => {}
        _ = tokio::time::sleep(crate::PATIENCE) => panic!("farewell timed out"),
    }
}

#[tokio::test]
async fn disconnect_without_a_farewell_still_fails() {
    let (socket, server) = tokio::io::duplex(4096);
    drop(server);
    let (mut client, rx) = Client::new(mpsc::unbounded_channel().0);
    client.request(C::Detach, None).unwrap();
    let (incoming, _events) = mpsc::channel(1);
    let error = stream::drive(socket, 0, &incoming, rx).await.unwrap_err();
    assert!(matches!(
        error.kind(),
        io::ErrorKind::BrokenPipe | io::ErrorKind::UnexpectedEof
    ));
}

#[tokio::test]
async fn terminal_burst_survives_a_stalled_writer() {
    let (mut client, mut rx) = Client::new(mpsc::unbounded_channel().0);
    let keys = (b'a'..=b'z').cycle().take(2000);
    for key in keys.clone() {
        client
            .binary(C::TerminalInput { id: 4, len: 1 }, &[key], None)
            .unwrap();
    }
    let (mut reader, writer) = tokio::io::duplex(64);
    let drain = tokio::spawn(async move { wire::write(writer, &mut rx).await });
    for (i, key) in keys.enumerate() {
        assert!(matches!(wire::read(&mut reader).await.unwrap(),
            ClientFrame::Request { id, request: C::TerminalInput { id: 4, len: 1 } } if id == i as u64 + 1));
        assert_eq!(wire::payload(&mut reader, 1).await.unwrap(), [key]);
        client.acknowledge(i as u64 + 1).unwrap();
    }
    client.request(C::Detach, None).unwrap();
    assert!(matches!(
        wire::read(&mut reader).await.unwrap(),
        ClientFrame::Request {
            request: C::Detach,
            ..
        }
    ));
    drop(client);
    drain.await.unwrap().unwrap();
}

#[test]
fn a_snapshot_preserves_only_the_submitters_draft_on_checkout_failure() {
    let mut daemon = App::default();
    let (id, _) = daemon
        .create_shared(
            "/work".into(),
            NewSession {
                prepare: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let mut author = Viewer::new();
    let local = author.summary(&daemon);
    author.app.submit_shared(local, "pending".into(), None);
    author.sync();
    let C::Session(W::Submit {
        session,
        text,
        origin,
        ..
    }) = author.request()
    else {
        panic!()
    };
    assert_eq!(session, daemon.current().unwrap().uuid);
    daemon.submit_shared(id, text, origin);
    author.receive(E::Reply {
        id: author.client.next,
        result: Ok(R::Ok),
    });
    let mut observer = Viewer::new();
    for viewer in [&mut author, &mut observer] {
        viewer.summary(&daemon);
        viewer.client.snapshot(
            &mut viewer.app,
            session_snapshot(daemon.current().unwrap(), &daemon.default_backend),
        );
        viewer.sync();
        assert!(viewer.requests.is_empty());
    }
    daemon.fail_setup(id, "failed".into());
    for (viewer, expected) in [(&mut author, "pending"), (&mut observer, "")] {
        let local = viewer.summary(&daemon);
        assert_eq!(viewer.app.sessions()[local.index()].draft, expected);
        viewer.sync();
        assert!(viewer.requests.is_empty());
    }
}

#[test]
fn a_direct_submission_sends_one_request_even_with_the_agent_effect() {
    let mut viewer = Viewer::new();
    viewer.app.open("/work".into());
    let id = viewer.app.current().unwrap().id;
    let effect = viewer.app.submit_shared(id, "send once".into(), None);
    viewer.client.sync(&mut viewer.app, &effect).unwrap();
    viewer
        .client
        .effect(&mut viewer.app, &mut viewer.tui, effect)
        .unwrap();
    viewer.sync();
    let uuid = viewer.app.current().unwrap().uuid;
    assert!(matches!(viewer.request(), C::Session(W::CreateSession { uuid: u, .. }) if u == uuid));
    assert!(
        matches!(viewer.request(), C::Session(W::Submit { session, text, .. }) if session == uuid && text == "send once")
    );
    assert!(matches!(viewer.request(), C::SetFocus { session: Some(u) } if u == uuid));
    assert!(matches!(viewer.request(), C::SubscribeSession { session, .. } if session == uuid));
    assert!(viewer.requests.is_empty());
}

#[test]
fn a_focused_completion_acknowledges_the_daemon_timestamp_once() {
    let (daemon, run) = running();
    let mut viewer = Viewer::new();
    let id = viewer.summary(&daemon);
    let session = daemon.current().unwrap().uuid;
    viewer.app.dispatch(Command::Focus(id));
    viewer.sync();
    while viewer.requests.try_recv().is_ok() {}
    viewer.client.snapshot(
        &mut viewer.app,
        session_snapshot(daemon.current().unwrap(), &daemon.default_backend),
    );
    viewer.receive(E::AgentEvent(
        session,
        AgentEvent::turn(run, Change::Finished(Outcome::Completed)),
    ));
    viewer.sync();
    assert!(viewer.requests.is_empty());
    let mut summary = SessionSummary::from_session(daemon.workspace(), daemon.current().unwrap());
    summary.active_turn = None;
    summary.summary.result = Some(naive_core::LastResult::Completed);
    summary.summary.completed_at = 123456;
    summary.summary.read_at = 0;
    viewer.receive(E::SessionUpdated(Box::new(summary)));
    assert!(viewer.app.take_workspace_commands().is_empty());
    viewer.sync();
    viewer.sync();
    assert!(
        matches!(viewer.request(), C::Session(W::MarkRead {session:uuid,completed_at:123456}) if uuid==session)
    );
    assert!(viewer.requests.is_empty());
}

#[test]
fn edits_and_terminal_batches_share_one_request_window() {
    use TerminalCommand::{Resize, Write};
    let mut viewer = Viewer::new();
    let id = viewer.app.workspace_mut().create("/work".into());
    let uuid = viewer.app.sessions()[id.index()].uuid;
    for i in 0..200 {
        assert!(
            viewer
                .app
                .set_link(id, format!("link-{i}"), Some("open".into()))
        );
    }
    viewer.sync();
    let size = naive_pty::PtySize {
        cols: 90,
        rows: 30,
        ..Default::default()
    };
    let mut batch = vec![
        Write(4, vec![b'a']),
        Write(4, vec![b'b']),
        Resize(4, size),
        Write(4, vec![b'c']),
        Write(5, vec![b'd']),
    ];
    viewer.client.terminal_batch(&mut batch).unwrap();
    assert!(batch.is_empty());
    assert_eq!(viewer.requests.len(), REQUEST_WINDOW);
    let reply = |viewer: &mut Viewer, id| {
        viewer.receive(E::Reply {
            id,
            result: Ok(R::Ok),
        })
    };
    reply(&mut viewer, 2);
    reply(&mut viewer, 2);
    assert_eq!(viewer.requests.len(), REQUEST_WINDOW + 1);
    for id in 1..=204 {
        let bytes = viewer.requests.try_recv().unwrap();
        let mut payload = bytes.as_slice();
        let Some(ClientFrame::Request { id: sent, request }) =
            naive_protocol::frame::decode(&mut payload).unwrap()
        else {
            panic!()
        };
        assert_eq!(sent, id);
        match (id, request) {
            (
                1..=200,
                C::Session(W::SetLink {
                    session,
                    key,
                    value,
                }),
            ) => {
                assert_eq!(session, uuid);
                assert_eq!(key, format!("link-{}", id - 1));
                assert_eq!(value.as_deref(), Some("open"));
            }
            (201, C::TerminalInput { id: 4, len: 2 }) => assert_eq!(payload, b"ab"),
            (202, C::TerminalResize { id: 4, size: sent }) => {
                assert_eq!(sent, terminal::size(size))
            }
            (203, C::TerminalInput { id: 4, len: 1 }) => assert_eq!(payload, b"c"),
            (204, C::TerminalInput { id: 5, len: 1 }) => assert_eq!(payload, b"d"),
            (_, other) => panic!("unexpected request {id}: {other:?}"),
        }
        if id != 2 {
            reply(&mut viewer, id);
        }
        assert!(viewer.client.in_flight.len() <= REQUEST_WINDOW);
    }
    assert!(viewer.requests.is_empty());
    assert!(viewer.client.in_flight.is_empty());
    assert!(viewer.client.backlog.is_empty());
}

#[test]
fn plugin_frames_follow_queued_edits_without_consuming_request_slots() {
    use naive_protocol::PluginMessage::PluginEvent;
    let mut viewer = Viewer::new();
    let id = viewer.app.workspace_mut().create("/work".into());
    for i in 0..=REQUEST_WINDOW {
        assert!(viewer.app.set_link(id, i.to_string(), Some("open".into())));
    }
    viewer.sync();
    for topic in ["edited", "ready"] {
        viewer
            .client
            .send(
                ClientFrame::Plugin(PluginEvent {
                    topic: topic.into(),
                    payload: None,
                }),
                &[],
            )
            .unwrap();
    }
    assert!(viewer.app.set_link(id, "last".into(), Some("open".into())));
    viewer.sync();
    for i in 0..REQUEST_WINDOW {
        assert!(
            matches!(viewer.request(), C::Session(W::SetLink { key, .. }) if key == i.to_string())
        );
    }
    assert!(viewer.requests.is_empty());
    viewer.client.acknowledge(1).unwrap();
    assert!(
        matches!(viewer.request(), C::Session(W::SetLink { key, .. }) if key == REQUEST_WINDOW.to_string())
    );
    for expected in ["edited", "ready"] {
        let bytes = viewer.requests.try_recv().unwrap();
        assert!(
            matches!(naive_protocol::frame::decode(&mut bytes.as_slice()).unwrap(),
            Some(ClientFrame::Plugin(PluginEvent { topic, .. })) if topic == expected)
        );
    }
    assert!(viewer.requests.is_empty());
    viewer.client.acknowledge(2).unwrap();
    assert!(matches!(viewer.request(), C::Session(W::SetLink { key, .. }) if key == "last"));
}

#[test]
fn terminal_close_uses_wire_id_and_waits_for_exit() {
    let mut v = Viewer::new();
    v.app.open("/work".into());
    v.app
        .show_new_terminal(
            7,
            TerminalSpec {
                host: None,
                cwd: "/work".into(),
                argv: vec![],
            },
            TerminalPlacement::Window,
        )
        .unwrap();
    v.client.ids.wire.insert(7, 81);
    v.client
        .effect(&mut v.app, &mut v.tui, Effect::CloseTerminal(7))
        .unwrap();
    assert!(matches!(v.request(), C::CloseTerminal(81)));
    assert_eq!(v.app.terminals().len(), 1);
    assert_eq!(v.app.terminal_windows().count(), 1);
    v.receive(E::TerminalExited {
        id: 7,
        seq: 1,
        status: None,
    });
    assert!(v.app.terminals().is_empty());
    assert_eq!(v.app.terminal_windows().count(), 0);
}

#[test]
fn active_turn_and_setup_preserve_prior_result_and_read_watermark() {
    let (daemon, _) = running();
    let mut viewer = Viewer::new();
    let mut summary = SessionSummary::from_session(daemon.workspace(), daemon.current().unwrap());
    summary.summary = naive_core::Summary {
        completed_at: 400,
        read_at: 321,
        result: Some(naive_core::LastResult::Interrupted),
    };
    let expected = summary.summary;
    let id = viewer.client.summary(&mut viewer.app, summary.clone());
    assert_eq!(viewer.app.sessions()[id.index()].summary, expected);
    assert_eq!(
        viewer.app.sessions()[id.index()].advertised,
        Some(naive_core::AdvertisedTurn::Running)
    );
    let setup = Some(naive_core::Setup::Running {
        since: std::time::UNIX_EPOCH,
        step: Some("fetch".into()),
    });
    summary.active_turn = None;
    summary.setup = setup.clone();
    viewer.client.summary(&mut viewer.app, summary);
    assert_eq!(viewer.app.sessions()[id.index()].setup, setup);
    assert_eq!(viewer.app.sessions()[id.index()].summary, expected);
}

#[test]
fn advertised_turn_takes_precedence_over_prior_result_in_lua() {
    use naive_core::AdvertisedTurn;
    let (daemon, _) = running();
    let mut viewer = Viewer::new();
    let mut summary = SessionSummary::from_session(daemon.workspace(), daemon.current().unwrap());
    summary.summary = naive_core::Summary {
        completed_at: 400,
        read_at: 400,
        result: Some(LastResult::Completed),
    };
    let mut observed = Vec::new();
    for (turn, read_at) in [
        (Some(AdvertisedTurn::NeedsInput), 400),
        (Some(AdvertisedTurn::Running), 321),
        (None, 321),
    ] {
        summary.active_turn = turn;
        summary.summary.read_at = read_at;
        let id = viewer.client.summary(&mut viewer.app, summary.clone());
        assert!(viewer.app.sessions()[id.index()].active_turn().is_none());
        viewer.runtime.projection_changed();
        let (_, flags) = viewer
            .runtime
            .run_action(
                &mut viewer.app,
                "naive.eval",
                "run",
                &format!(
                    r#"local s = naive.sessions.list({{id={}}})[1]
            return s.finished, s.unread, require("naive.sessions").blocked(s)"#,
                    id.index() + 1
                ),
            )
            .unwrap();
        observed.push(flags);
    }
    assert_eq!(
        observed,
        [
            "false\tfalse\ttrue",
            "false\tfalse\tfalse",
            "true\ttrue\tfalse"
        ]
    );
}
