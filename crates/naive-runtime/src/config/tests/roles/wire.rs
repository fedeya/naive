use super::*;
use crate::SessionEvent;
use naive_protocol::{
    ClientFrame, ClientRequest, DaemonEvent, PluginMessage, PluginResult, Uuid, frame,
};

fn timers(side: &mut Side) -> bool {
    let mut redraw = false;
    while side
        .runtime
        .next_timer()
        .is_some_and(|due| due <= std::time::Instant::now())
    {
        redraw |= side.runtime.update(&mut side.app, Msg::Timer).redraw;
        side.check();
    }
    redraw
}

fn send(daemon: &mut Side, peer: u64, msg: ClientFrame) {
    let bytes = frame::encode(&msg).unwrap();
    match frame::decode(&mut bytes.as_slice()).unwrap().unwrap() {
        ClientFrame::Plugin(message) => {
            daemon.runtime.receive_plugin(Some(peer), &message).unwrap()
        }
        ClientFrame::Request {
            request: ClientRequest::SetFocus { session },
            ..
        } => daemon.runtime.set_peer_focus(peer, session).unwrap(),
        other => panic!("{other:?}"),
    }
}

fn focus(daemon: &mut Side, peer: u64, session: Option<Uuid>) {
    send(
        daemon,
        peer,
        ClientFrame::Request {
            id: 1,
            request: ClientRequest::SetFocus { session },
        },
    );
}

fn pump(daemon: &mut Side, clients: &mut [(u64, &mut Side)]) {
    for _ in 0..50 {
        let mut busy = false;
        for (peer, client) in &mut *clients {
            timers(client);
            for msg in client.runtime.drain_plugins() {
                assert_eq!(msg.peer_id, None);
                send(daemon, *peer, ClientFrame::Plugin(msg.message));
                busy = true;
            }
        }
        timers(daemon);
        for msg in daemon.runtime.drain_plugins() {
            if matches!(msg.message, PluginMessage::PluginReply { .. }) {
                assert!(msg.peer_id.is_some());
            }
            let bytes = frame::encode(&DaemonEvent::Plugin(msg.message)).unwrap();
            for (peer, client) in &mut *clients {
                if msg.peer_id.is_none_or(|id| id == *peer) {
                    let Some(DaemonEvent::Plugin(message)) =
                        frame::decode(&mut bytes.as_slice()).unwrap()
                    else {
                        panic!()
                    };
                    client.runtime.receive_plugin(None, &message).unwrap();
                    busy = true;
                }
            }
        }
        if !busy {
            return;
        }
    }
    panic!("bridge did not settle")
}

fn connect(daemon: &mut Side, peer: u64, client: &mut Side) {
    daemon.runtime.connect_peer(peer).unwrap();
    client.runtime.attach_bridge().unwrap();
}

#[test]
fn a_client_reads_files_and_runs_programs_where_the_sessions_are() {
    let mut daemon = Side::new("", Role::Daemon);
    daemon.runtime.attach_bridge().unwrap();
    let mut client = Side::new("", Role::Client);
    connect(&mut daemon, 1, &mut client);
    daemon.lua(
        r#"
        naive.system = function(command, opts)
          eq({ "git", "status" }, command)
          eq("/far/project", opts.cwd)
          return { code = 0, stdout = opts.binary and "\0\255é" or "clean", stderr = "" }
        end
        naive.fs.read = function(path)
          if path == "/far/image" then return "\137PNG\0\200" end
          return nil, "Not found"
        end
        naive.fs.index = function(path)
          eq("/far/project", path)
          return function(query, limit) return { query .. limit } end
        end
        "#,
    );
    client.lua(
        r#"
        naive.system = function() error("ran on the wrong computer") end
        naive.fs.read = naive.system
        naive.defer(0, function()
          local host = naive.host
          text = host.system({ "git", "status" }, { cwd = "/far/project" })
          bytes = host.system({ "git", "status" }, { cwd = "/far/project", binary = true })
          image = host.read("/far/image")
          _, missing = host.read("/far/nothing")
          found = host.index("/far/project")("main", 5)
        end)
        "#,
    );
    pump(&mut daemon, &mut [(1, &mut client)]);
    client.lua(
        r#"
        eq("clean", text.stdout)
        assert(bytes.stdout == "\0\255é")
        assert(image == "\137PNG\0\200")
        eq("Not found", missing)
        eq({ "main5" }, found)
        "#,
    );
}

#[test]
fn binary_replies_survive_both_directions_and_nested_arrays() {
    let handlers = r#"
        local bytes = {}
        for i = 0, 255 do bytes[i+1] = string.char(i) end
        binary = table.concat(bytes)
        naive.bridge.handle("demo.bytes", function(raw)
          if raw then return binary end
          return { data = { binary, naive.json.null, { [""] = binary } }, label = "Café" }
        end)
    "#;
    let calls = r#"
        naive.bridge.call("demo.bytes", true, function(value) raw = value end)
        naive.bridge.call("demo.bytes", false, function(value) nested = value end)
    "#;
    let check = r#"
        assert(binary == raw and nested.data[1] == binary and nested.data[3][""] == binary)
        assert(nested.data[2] == naive.json.null and nested.label == "Café")
    "#;
    let mut daemon = Side::new(handlers, Role::Daemon);
    daemon.runtime.attach_bridge().unwrap();
    let mut client = Side::new(handlers, Role::Client);
    connect(&mut daemon, 1, &mut client);
    client.lua(calls);
    daemon.lua(calls);
    pump(&mut daemon, &mut [(1, &mut client)]);
    client.lua(check);
    daemon.lua(check);
}

#[test]
fn bridge_distinguishes_null_from_nil_in_events_arguments_and_replies() {
    let handlers = r#"
        events, arguments = {}, {}
        naive.bridge.on("demo.event", function(value)
          table.insert(events, value == naive.json.null and "null" or type(value))
        end)
        naive.bridge.handle("demo.echo", function(value)
          table.insert(arguments, value == naive.json.null and "null" or type(value))
          return value
        end)
    "#;
    let calls = r#"
        replies = {}
        local function done(value, reason)
          assert(reason == nil, reason)
          table.insert(replies, value == naive.json.null and "null" or type(value))
        end
        naive.bridge.emit("demo.event", naive.json.null)
        naive.bridge.emit("demo.event")
        naive.bridge.call("demo.echo", naive.json.null, done)
        naive.bridge.call("demo.echo", nil, done)
    "#;
    let received = r#"eq({"null", "nil"}, events) eq({"null", "nil"}, arguments)"#;
    let replied = r#"eq({"null", "nil"}, replies)"#;

    let mut combined = Side::new(handlers, Role::Combined);
    combined.lua(calls);
    timers(&mut combined);
    combined.lua(received);
    combined.lua(replied);

    let mut daemon = Side::new(handlers, Role::Daemon);
    daemon.runtime.attach_bridge().unwrap();
    let mut client = Side::new("", Role::Client);
    connect(&mut daemon, 1, &mut client);
    client.lua(calls);
    pump(&mut daemon, &mut [(1, &mut client)]);
    daemon.lua(received);
    client.lua(replied);
}

#[test]
fn losing_a_snapshot_keeps_cached_keys_until_a_live_reply_retires_them() {
    let init = r#"state = naive.bridge.shared("demo.values")"#;
    let mut daemon = Side::new(init, Role::Daemon);
    daemon.runtime.attach_bridge().unwrap();
    daemon.lua(r#"state.set("key", 42)"#);
    let mut client = Side::new(init, Role::Client);
    connect(&mut daemon, 1, &mut client);
    pump(&mut daemon, &mut [(1, &mut client)]);
    client.lua(r#"eq(42, state.get("key"))"#);
    daemon.runtime.disconnect_peer(1).unwrap();
    client.runtime.detach_bridge().unwrap();
    timers(&mut client);

    connect(&mut daemon, 2, &mut client);
    for msg in client.runtime.drain_plugins() {
        send(&mut daemon, 2, ClientFrame::Plugin(msg.message));
    }
    timers(&mut daemon);
    daemon.runtime.disconnect_peer(2).unwrap();
    client.runtime.detach_bridge().unwrap();
    timers(&mut client);
    client.lua(r#"eq(42, state.get("key"))"#);

    daemon.lua("state.dispose()");
    connect(&mut daemon, 3, &mut client);
    pump(&mut daemon, &mut [(3, &mut client)]);
    client.lua(r#"eq(nil, state.get("key"))"#);
}

#[test]
fn focus_lasts_until_the_last_peer_focusing_the_session_disconnects() {
    let mut daemon = Side::new("", Role::Daemon);
    daemon.runtime.attach_bridge().unwrap();
    let session = Uuid::from_u128(1);
    daemon.lua(&format!(r#"session = "{session}""#));
    for peer in [1, 2] {
        daemon.runtime.connect_peer(peer).unwrap();
        focus(&mut daemon, peer, Some(session));
    }
    daemon.lua("eq(true, naive.bridge.focused(session))");
    daemon.runtime.disconnect_peer(1).unwrap();
    daemon.lua("eq(true, naive.bridge.focused(session))");
    daemon.runtime.disconnect_peer(2).unwrap();
    daemon.lua("eq(false, naive.bridge.focused(session))");
}

#[test]
fn a_client_cannot_query_workspace_focus() {
    let mut client = Side::new("", Role::Client);
    client.lua(r#"fails("wrap in naive.on_daemon", naive.bridge.focused, "s1")"#);
}

#[test]
fn independent_clients_share_state_and_protect_each_others_worktrees() {
    let init = format!(
        r#"{WORKTREES}
        state = naive.bridge.shared("demo.values")
        naive.on_client(function()
          naive.bridge.handle("demo.who", function() asked = true return "here" end)
        end)
    "#
    );
    let mut daemon = Side::new(&init, Role::Daemon);
    daemon.runtime.attach_bridge().unwrap();
    daemon.lua(SESSIONS);
    daemon.lua(CHECKOUT);
    daemon.lua(
        r#"
        sessions[1].uuid = "00000000-0000-0000-0000-000000000001"
        sessions[2].uuid = "00000000-0000-0000-0000-000000000002"
        naive.bridge.handle("demo.peer", function(_, peer) return peer end)
        naive.bridge.on("demo.target", function(_, peer)
          naive.bridge.call("demo.who", nil, function(value) who = value end, peer)
        end)
    "#,
    );
    let mut one = Side::new(&init, Role::Client);
    connect(&mut daemon, 1, &mut one);
    pump(&mut daemon, &mut [(1, &mut one)]);
    daemon.lua(r#"state.set("old", { ok = true })"#);
    pump(&mut daemon, &mut [(1, &mut one)]);
    let mut two = Side::new(&init, Role::Client);
    connect(&mut daemon, 2, &mut two);
    pump(&mut daemon, &mut [(1, &mut one), (2, &mut two)]);
    for client in [&mut one, &mut two] {
        client.lua(
            r#"
            eq({ ok = true }, state.get("old"))
            naive.bridge.call("demo.peer", nil, function(value) peer = value end)
        "#,
        );
    }
    two.lua(r#"naive.bridge.emit("demo.target")"#);
    pump(&mut daemon, &mut [(1, &mut one), (2, &mut two)]);
    one.lua(r#"eq("1", peer) eq(nil, asked)"#);
    two.lua(r#"eq("2", peer) eq(true, asked)"#);
    daemon.lua(r#"eq("here", who)"#);

    focus(&mut daemon, 1, Some(Uuid::from_u128(1)));
    one.lua(
        r#"
        naive.bridge.call("worktrees.list", { root = "/work" }, function(result)
          local row = result.rows[1]
          assert(row.days)
          function clean()
            naive.bridge.call("worktrees.clean", {root = "/work", snapshot = row.snapshot},
              function(ok, reason) outcome = ok or reason end)
          end
        end)
    "#,
    );
    pump(&mut daemon, &mut [(1, &mut one), (2, &mut two)]);
    focus(&mut daemon, 2, Some(Uuid::from_u128(2)));
    one.lua("clean()");
    daemon.lua(r#"notice = naive.notify("Working", { kind = "loading" })"#);
    pump(&mut daemon, &mut [(1, &mut one), (2, &mut two)]);
    one.lua(r#"eq("Active", outcome)"#);
    daemon.lua("eq({}, cleaned)");
    assert_eq!(notification(&two.runtime).as_deref(), Some("Working"));
    let mut late = Side::new("", Role::Client);
    connect(&mut daemon, 4, &mut late);
    pump(
        &mut daemon,
        &mut [(1, &mut one), (2, &mut two), (4, &mut late)],
    );
    assert_eq!(notification(&late.runtime).as_deref(), Some("Working"));
    daemon.runtime.disconnect_peer(4).unwrap();

    daemon.runtime.disconnect_peer(2).unwrap();
    two.runtime.detach_bridge().unwrap();
    timers(&mut two);
    assert_eq!(notification(&two.runtime), None);
    assert_eq!(notification(&one.runtime).as_deref(), Some("Working"));
    daemon.lua(r#"state.set("old", nil) state.set("new", 42) notice:close()"#);
    one.lua("clean()");
    pump(&mut daemon, &mut [(1, &mut one)]);
    one.lua(r#"eq(true, outcome) eq(nil, state.get("old"))"#);
    daemon.lua(r#"eq({"/trees/old"}, cleaned)"#);

    connect(&mut daemon, 3, &mut two);
    pump(&mut daemon, &mut [(1, &mut one), (3, &mut two)]);
    two.lua(r#"eq(nil, state.get("old")) eq(42, state.get("new"))"#);
    daemon.lua("state.dispose()");
    pump(&mut daemon, &mut [(1, &mut one), (3, &mut two)]);
    for client in [&mut one, &mut two] {
        client.lua(r#"eq(nil, state.get("new"))"#);
    }
}

#[test]
fn a_departing_peer_only_abandons_its_own_calls() {
    let mut daemon = Side::new("", Role::Daemon);
    daemon.runtime.attach_bridge().unwrap();
    daemon.runtime.connect_peer(1).unwrap();
    daemon.runtime.connect_peer(2).unwrap();
    daemon.lua(
        r#"
        naive.bridge.handle("slow", function()
          naive.task.wait(function(done) resume = done end)
          return true
        end)
        naive.bridge.call("first", nil, function(_, reason) lost = reason end, "1")
        naive.bridge.call("either", nil, function(value) answer = value end)
    "#,
    );
    let calls = daemon.runtime.drain_plugins();
    let [first, either] = calls.as_slice() else {
        panic!()
    };
    assert_eq!(first.peer_id, Some(1));
    assert_eq!(either.peer_id, None);
    let PluginMessage::PluginRequest { id, .. } = first.message else {
        panic!()
    };
    send(
        &mut daemon,
        2,
        ClientFrame::Plugin(PluginMessage::PluginReply {
            id,
            result: PluginResult::Ok(true.into()),
            unhandled: false,
        }),
    );
    timers(&mut daemon);
    daemon.lua("eq(nil, lost)");
    let PluginMessage::PluginRequest { id, .. } = either.message else {
        panic!()
    };
    send(
        &mut daemon,
        1,
        ClientFrame::Plugin(PluginMessage::PluginRequest {
            id: u64::MAX,
            method: "slow".into(),
            payload: None,
        }),
    );
    timers(&mut daemon);
    daemon.runtime.disconnect_peer(1).unwrap();
    focus(&mut daemon, 2, Some(Uuid::nil()));
    daemon.lua(r#"eq(true, naive.bridge.focused("00000000-0000-0000-0000-000000000000"))"#);
    focus(&mut daemon, 2, None);
    daemon.lua(r#"eq(false, naive.bridge.focused("00000000-0000-0000-0000-000000000000"))"#);
    send(
        &mut daemon,
        2,
        ClientFrame::Plugin(PluginMessage::PluginReply {
            id,
            result: PluginResult::Ok(true.into()),
            unhandled: false,
        }),
    );
    timers(&mut daemon);
    daemon.lua(r#"eq("The connection was lost", lost) eq(true, answer) resume()"#);
    timers(&mut daemon);
    assert!(daemon.runtime.drain_plugins().is_empty());
}

#[test]
fn native_events_use_the_local_session_in_each_role() {
    for role in ROLES {
        let mut side = Side::new(
            r#"
            seen = {}
            naive.sessions.events.request:on(function(e) seen.request = e.request_id end)
            naive.sessions.events.finished:on(function(e) seen.finish, seen.turn = e.outcome, e.turn_uuid end)
            naive.sessions.events.moved:on(function(e) seen.move = {e.from, e.from_root, e.followed, e.session.cwd} end)
        "#,
            role,
        );
        let (token, _) = side.app.launch("/work".into(), Default::default()).unwrap();
        side.runtime
            .update(&mut side.app, Msg::Resolved(token, Ok("/work".into())));
        let id = side.app.current().unwrap().id;
        for event in [
            SessionEvent::Request("r1".into()),
            SessionEvent::Finish {
                turn: naive_client::Uuid::nil(),
                result: naive_client::LastResult::Interrupted,
            },
            SessionEvent::Moved {
                from: "/old".as_ref(),
                from_root: "/root".as_ref(),
                followed: true,
            },
        ] {
            side.runtime.emit_session(&mut side.app, id, event);
        }
        timers(&mut side);
        side.lua(r#"eq({request="r1", finish="interrupted", turn="00000000-0000-0000-0000-000000000000", move={"/old", "/root", true, "/work"}}, seen)"#);
    }
}

#[test]
fn mounted_hosts_isolate_topics_replies_and_service_failures() {
    let mut side = Side::new("", Role::Client);
    side.runtime.attach_bridge().unwrap();
    side.runtime.drain_plugins();
    side.lua(
        r#"
 eq(1,#naive.hosts.list())
 naive.hosts.connect({name="studio",command={"pipe"},key="key"},function(ok) ready=ok end)
 "#,
    );
    let requests = side.runtime.host_requests().unwrap();
    assert_eq!(requests[0].0, "studio");
    assert_eq!(requests[0].1.as_ref().unwrap()["command"][0], "pipe");
    side.runtime
        .host_changed("studio", Some("Studio"), None)
        .unwrap();
    timers(&mut side);
    side.lua(
        r#"
 assert(ready and naive.hosts.list()[2].name=="studio")
 local opts={host="studio"}
 naive.bridge.on("test.topic",function() wrong=true end)
 naive.bridge.on("test.topic",function(_,host) origin=host end,opts)
 naive.bridge.handle("test.answer",function(_,host) return host end,opts)
 naive.bridge.emit("test.emit",{},opts)
 naive.host.system({"pwd"},opts,function(result) failure=result.error or "wrong reply" end)
 "#,
    );
    let sent = side.runtime.drain_plugins();
    assert!(sent.iter().any(|m| m.host.as_deref() == Some("studio")
        && matches!(&m.message,PluginMessage::PluginEvent{topic,..} if topic=="test.emit")));
    let id = sent
        .iter()
        .find_map(|m| match &m.message {
            PluginMessage::PluginRequest { id, method, .. }
                if method == "naive.host.system" && m.host.as_deref() == Some("studio") =>
            {
                Some(*id)
            }
            _ => None,
        })
        .unwrap();
    side.runtime
        .receive_plugin(
            None,
            &PluginMessage::PluginReply {
                id,
                result: PluginResult::Empty,
                unhandled: false,
            },
        )
        .unwrap();
    for msg in [
        PluginMessage::PluginEvent {
            topic: "test.topic".into(),
            payload: None,
        },
        PluginMessage::PluginRequest {
            id: 42,
            method: "test.answer".into(),
            payload: None,
        },
    ] {
        side.runtime
            .receive_host_plugin(Some("studio"), &msg)
            .unwrap();
    }
    timers(&mut side);
    side.lua(r#"assert(not wrong and not failure and origin=="studio"); naive.hosts.disconnect("studio")"#);
    assert!(side.runtime.drain_plugins().iter().any(|m| {
        m.host.as_deref() == Some("studio")
            && matches!(&m.message, PluginMessage::PluginReply {
                id: 42, result: PluginResult::Ok(v), unhandled: false
            } if v == "studio")
    }));
    assert_eq!(
        side.runtime.host_requests().unwrap(),
        [("studio".into(), None)]
    );
    side.runtime.host_changed("studio", None, None).unwrap();
    timers(&mut side);
    side.lua(r#"eq("The connection was lost",failure)"#);
}

#[test]
fn lua_creates_a_session_on_the_requested_host_after_resolution() {
    let mut side = Side::new("", Role::Client);
    side.runtime.attach_bridge().unwrap();
    side.runtime
        .host_changed("studio", Some("Studio"), None)
        .unwrap();
    timers(&mut side);
    side.app.record_workspace_commands(true);
    side.lua(
        r#"
        package.loaded.mounted = { create = function()
          naive.sessions.create { host = "studio", cwd = "/work", backend = "remote-only" }
          return ""
        end }
    "#,
    );
    let (update, _) = side
        .runtime
        .run_action(&mut side.app, "mounted", "create", "")
        .unwrap();
    let Effect::Open(token, path) = update.single() else {
        panic!()
    };
    assert_eq!(side.app.open_host(token), Some("studio"));
    side.runtime
        .update(&mut side.app, Msg::Resolved(token, Ok(path)));
    side.lua(
        r#"
        local s = naive.sessions.list({active=true})[1]
        assert(s.host == "studio" and s.provider == "remote-only")
        naive.sessions.set_title(s.id, "on studio")
    "#,
    );
    assert!(matches!(side.app.take_workspace_commands().as_slice(),[
        naive_client::WorkspaceCommand::CreateSession{uuid,host:Some(host),..},
        naive_client::WorkspaceCommand::SetTitle{session,..}
    ] if host=="studio" && session==uuid));
}

#[test]
fn invalid_pinned_keys_do_not_block_other_hosts() {
    let mut daemon = Side::new("", Role::Daemon);
    daemon.lua(r#"fails("wrap in naive.on_client",naive.hosts.list)"#);
    let mut side = Side::new("", Role::Client);
    side.runtime.attach_bridge().unwrap();
    side.lua(
        r#"
      naive.hosts.connect({name="invalid",command={"pipe"},key=string.char(255)},function(ok,reason)
        failed = not ok and reason
      end)
      naive.hosts.connect({name="studio",command={"pipe"},key="key"})
    "#,
    );
    let requests = side.runtime.host_requests().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, "studio");
    for name in ["studio", "lab"] {
        side.runtime.host_changed(name, Some(name), None).unwrap();
    }
    timers(&mut side);
    side.lua(
        r#"
      assert(failed)
      local hosts=naive.hosts.list()
      assert(hosts[2].name=="lab" and hosts[3].name=="studio")
    "#,
    );
}

#[test]
fn backend_connections_use_the_active_sessions_catalog() {
    let mut side = Side::new("", Role::Client);
    side.runtime.attach_bridge().unwrap();
    side.runtime
        .host_changed("studio", Some("Studio"), None)
        .unwrap();
    side.runtime
        .host_providers("studio", vec!["remote-only".into()])
        .unwrap();
    timers(&mut side);
    let id = side.app.workspace_mut().restore_on_host(
        Some("studio".into()),
        "/work".into(),
        Default::default(),
    );
    side.app.dispatch(Command::Focus(id));
    side.lua(
        r#"
      eq({"remote-only"},naive.backends.list("studio"))
      fails("unknown backend",naive.sessions.connect,"codex")
      package.loaded.multi = {
        connect=function()
          naive.sessions.connect("remote-only")
          return ""
        end,
        on_host=function()
          naive.sessions.connect("remote-only", {host="studio"})
          return ""
        end,
        primary=function()
          naive.sessions.connect("codex", {host=false})
          return ""
        end,
      }
    "#,
    );
    let connect = |side: &mut Side, method| {
        side.runtime
            .run_action(&mut side.app, "multi", method, "")
            .unwrap()
            .0
            .single()
    };
    let remote = Effect::Connect("remote-only".into(), Some("studio".into()));
    assert_eq!(connect(&mut side, "connect"), remote);
    assert_eq!(
        connect(&mut side, "primary"),
        Effect::Connect("codex".into(), None)
    );
    side.app.open("/local".into());
    assert_eq!(connect(&mut side, "on_host"), remote);
}

#[test]
fn options_of_a_mounted_backend_need_no_session_there() {
    let mut side = Side::new("", Role::Client);
    side.runtime.attach_bridge().unwrap();
    side.runtime
        .host_changed("studio", Some("Studio"), None)
        .unwrap();
    timers(&mut side);
    let choice = |id: &str| naive_client::OptionChoice {
        id: id.into(),
        label: id.into(),
        detail: String::new(),
        options: vec![],
    };
    side.app.remote_provider(
        "studio",
        "codex".into(),
        naive_client::Capabilities {
            history: true,
            interrupt: true,
            steer: true,
            respond: true,
        },
        vec![naive_client::OptionSpec {
            id: "model".into(),
            name: "Model".into(),
            default: "far".into(),
            strict: false,
            choices: vec![choice("far"), choice("farther")],
        }],
        None,
    );
    side.lua(
        r#"
        package.loaded.multi = { read = function()
          local function values(overrides, opts)
            local found = {}
            for _, option in ipairs(naive.sessions.options("codex", overrides, nil, opts)) do
              found[#found + 1] = option.id .. "=" .. option.value
            end
            return found
          end
          eq({}, values())
          eq({}, values(nil, {host=false}))
          eq({"model=far"}, values(nil, {host="studio"}))
          eq({"model=farther"}, values({model="farther"}, {host="studio"}))
          eq({}, values(nil, {host="lab"}))
          return ""
        end }
    "#,
    );
    side.runtime
        .run_action(&mut side.app, "multi", "read", "")
        .unwrap();
}

#[test]
fn simultaneous_project_scans_can_finish_in_reverse_order() {
    let mut side = Side::new("", Role::Client);
    side.runtime.attach_bridge().unwrap();
    side.runtime
        .host_changed("studio", Some("Studio"), None)
        .unwrap();
    timers(&mut side);
    side.lua(
        r#"
      package.loaded.multi = { scans = function()
        naive.projects.scan(function(paths) here=paths[1] end)
        naive.projects.scan(function(paths) there=paths[1] end,{host="studio"})
        return ""
      end }
    "#,
    );
    let (update, _) = side
        .runtime
        .run_action(&mut side.app, "multi", "scans", "")
        .unwrap();
    let [Effect::Discover(local), Effect::Discover(remote)]: [Effect; 2] =
        update.effects.try_into().unwrap()
    else {
        panic!()
    };
    assert!(
        side.runtime
            .next_timer()
            .is_none_or(|due| due > std::time::Instant::now())
    );
    assert_eq!(side.app.scan_host(remote), Some("studio"));
    side.runtime.update(
        &mut side.app,
        Msg::Discovered(remote, vec!["/there".into()]),
    );
    side.runtime
        .update(&mut side.app, Msg::Discovered(local, vec!["/here".into()]));
    side.lua(r#"assert(here=="/here" and there=="/there")"#);
}

#[test]
fn lua_resumes_the_mounted_project_after_directory_resolution() {
    let mut side = Side::new("", Role::Client);
    side.runtime.attach_bridge().unwrap();
    side.runtime
        .host_changed("studio", Some("Studio"), None)
        .unwrap();
    timers(&mut side);
    let id = side.app.workspace_mut().restore_on_host(
        Some("studio".into()),
        "/work".into(),
        Default::default(),
    );
    side.app.open("/work".into());
    side.lua(
        r#"
      package.loaded.multi = { project = function()
        naive.projects.open("work",{host="studio"})
        return ""
      end }
    "#,
    );
    let (update, _) = side
        .runtime
        .run_action(&mut side.app, "multi", "project", "")
        .unwrap();
    let Effect::Open(token, _) = update.single() else {
        panic!()
    };
    side.runtime
        .update(&mut side.app, Msg::Resolved(token, Ok("/work".into())));
    side.check();
    assert_eq!(side.app.current().unwrap().id, id);
}

#[test]
fn mounted_clients_decline_missing_methods_without_racing_other_handlers() {
    let mut daemon = Side::new("", Role::Daemon);
    daemon.runtime.attach_bridge().unwrap();
    daemon.runtime.connect_scoped_peer(1, true).unwrap();
    daemon.runtime.connect_peer(2).unwrap();
    let mut side = Side::new("", Role::Client);
    side.runtime.attach_bridge().unwrap();
    side.runtime
        .host_changed("studio", Some("Studio"), None)
        .unwrap();
    timers(&mut side);
    side.runtime.drain_plugins();
    daemon.lua(
        r#"
        replies = {}
        for _, name in ipairs({"other", "missing", "target"}) do
          naive.bridge.call(name, nil, function(value, reason)
            assert(not replies[name])
            replies[name] = value or reason
          end, name == "target" and "1" or nil)
        end
    "#,
    );
    let requests = daemon.runtime.drain_plugins();
    assert_eq!(requests.len(), 3);
    for request in &requests {
        side.runtime
            .receive_host_plugin(Some("studio"), &request.message)
            .unwrap();
    }
    timers(&mut side);
    let declines = side.runtime.drain_plugins();
    assert_eq!(declines.len(), 3);
    for decline in declines {
        assert_eq!(decline.host.as_deref(), Some("studio"));
        assert!(matches!(
            decline.message,
            PluginMessage::PluginReply {
                unhandled: true,
                ..
            }
        ));
        send(&mut daemon, 1, ClientFrame::Plugin(decline.message));
    }
    timers(&mut daemon);
    daemon.lua(r#"eq({target="Nothing answers target"}, replies)"#);
    let mut other = Side::new("", Role::Client);
    other.runtime.attach_bridge().unwrap();
    other.runtime.drain_plugins();
    other.lua(r#"naive.bridge.handle("other", function() return "answered" end)"#);
    for request in requests.iter().filter(|req| req.peer_id.is_none()) {
        other
            .runtime
            .receive_plugin(None, &request.message)
            .unwrap();
    }
    timers(&mut other);
    for reply in other.runtime.drain_plugins() {
        send(&mut daemon, 2, ClientFrame::Plugin(reply.message));
    }
    timers(&mut daemon);
    daemon.lua(r#"eq({target="Nothing answers target", missing="Nothing answers missing", other="answered"}, replies)"#);
}

#[test]
fn quiet_host_changes_redraw_an_idle_client() {
    let mut side = Side::new("", Role::Client);
    side.runtime.attach_bridge().unwrap();
    timers(&mut side);
    side.runtime
        .host_changed("studio", Some("Studio"), None)
        .unwrap();
    timers(&mut side);
    for label in [None, Some("Studio")] {
        side.runtime.projection_changed();
        side.runtime.host_changed("studio", label, None).unwrap();
        assert!(timers(&mut side), "host change to {label:?} needs a frame");
    }
}
