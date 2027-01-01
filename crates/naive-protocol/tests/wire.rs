use naive_core::{
    Action, AgentEvent, Change, ConversationRef, LiveTurn, Outcome, Record, Workspace,
};
use naive_protocol::*;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

const ID: &str = "00000000-0000-0000-0000-000000000000";

fn golden<T: DeserializeOwned + Serialize>(expected: Value) -> T {
    let message: T = serde_json::from_value(expected.clone()).unwrap();
    assert_eq!(serde_json::to_value(&message).unwrap(), expected);
    message
}

#[test]
fn version_four_handshake_and_summary_exclude_private_state() {
    assert_eq!(VERSION, 4);
    assert!(compatible(4));
    assert!(!compatible(3));
    assert!(!compatible(0) && !compatible(1) && !compatible(2));
    golden::<ClientFrame>(json!({"Request":{"id":1,"request":{"Hello":4}}}));
    let mut ws = Workspace::default();
    let id = ws.restore_on_host(
        Some("lab".into()),
        "/work".into(),
        Record {
            uuid: Some(Uuid::nil()),
            draft: "private".into(),
            ..Default::default()
        },
    );
    ws.restore_window(id, 10);
    let summary = SessionSummary::from_session(&ws, ws.get(id).unwrap());
    let expected = json!({
        "uuid": ID, "host":"lab", "cwd":"/work", "project":null, "title":null,
        "stage":null, "links":{}, "setup":null,"active_turn":null,"summary":{"completed_at":0,"read_at":0,"result":null},
        "background":0, "context":null,"conversation":null,
        "activity":0, "updated_at":0, "backend":null, "options":{}, "parent_uuid":null
    });
    assert_eq!(serde_json::to_value(summary).unwrap(), expected);
    golden::<DaemonEvent>(json!({"SessionUpdated":expected}));
    golden::<DaemonEvent>(json!({"Reply":{"id":1,"result":{"Ok":{"Welcome":{
        "version":4,"daemon_id":ID,"storage_failed":false,"host_label":"lab","capabilities":{"remote":false,"control":null,"turn_relations":true,"search_turns":true,"sync_history":true},
        "providers":[{"name":"p","offline":"missing executable","capabilities":{"history":true,"interrupt":true,
            "respond":true,"steer":true},"options":[]}],
        "sessions":[expected],"terminals":[]
    }}}}}));
    let local = ws.open("/work".into());
    assert_ne!(id, local);
    assert!(ws.get(local).unwrap().host.is_none());
    ws.project(id, "/moved".into(), Record::default());
    assert_eq!(ws.get(id).unwrap().host.as_deref(), Some("lab"));
    assert_eq!(ws.get(id).unwrap().draft, "private");
}

#[test]
fn late_subscribers_see_setup_and_activity_without_acknowledging_new_results() {
    let mut ws = Workspace::default();
    let id = ws.restore(
        "/w".into(),
        Record {
            pending: true,
            ..Default::default()
        },
    );
    ws.set_draft(id, "queued".into());
    assert!(ws.queue(id));
    let session = ws.get(id).unwrap();
    let snapshot = SessionSnapshot {
        session: session.uuid,
        queued_prompt: session.latest().map(|t| t.prompt.clone()),
        turns: vec![],
        live: None,
        has_older: false,
    };
    assert_eq!(
        serde_json::to_value(snapshot).unwrap()["queued_prompt"],
        "queued"
    );
    ws.fail_setup(id, "checkout failed".into());
    let summary = SessionSummary::from_session(&ws, ws.get(id).unwrap());
    assert_eq!(
        summary.setup,
        Some(naive_core::Setup::Failed("checkout failed".into()))
    );

    let id = ws.create("/another".into());
    ws.set_draft(id, "run".into());
    let run = ws.submit(id).unwrap().run;
    let conversation = ConversationRef {
        provider: "p".into(),
        native_id: "n".into(),
    };
    let context = naive_core::ContextWindow { used: 3, limit: 10 };
    ws.apply(AgentEvent::turn(run, Change::Started(conversation.clone())));
    ws.apply(AgentEvent::Context { run, context });
    ws.apply(AgentEvent::Options {
        run,
        options: [("model".into(), "gemini".into())].into_iter().collect(),
    });
    ws.apply(AgentEvent::Background { run, count: 2 });
    ws.apply(AgentEvent::turn(run, Change::Finished(Outcome::Completed)));
    let summary = SessionSummary::from_session(&ws, ws.get(id).unwrap());
    assert_eq!(summary.conversation, Some(conversation));
    assert_eq!(summary.background, 2);
    assert_eq!(summary.context, Some(context));
    assert_eq!(
        summary.options.get("model").map(String::as_str),
        Some("gemini")
    );
    assert!(summary.summary.completed_at > 0);
    ws.mark_read(id, summary.summary.completed_at - 1);
    assert!(ws.get(id).unwrap().summary.unread());
    let ClientRequest::Session(WorkspaceCommand::MarkRead {
        session,
        completed_at: through,
    }) = summary.mark_read()
    else {
        panic!()
    };
    assert_eq!(
        (session, through),
        (summary.uuid, summary.summary.completed_at)
    );
    ws.mark_read(id, through);
    assert!(!ws.get(id).unwrap().summary.unread());
}

#[test]
fn commands_and_host_services() {
    for request in [
        json!({"SetFocus":{"session":ID}}),
        json!({"SetFocus":{"session":null}}),
        json!({"SubscribeSession":{"session":ID,"follow":true}}),
        json!({"UnsubscribeSession":ID}),
        json!({"LoadOlder":ID}),
        json!({"TurnRelations":{"Save":{"from":ID,"to":ID,"kind":"k","data":{"n":1}}}}),
        json!({"TurnRelations":{"Find":{"turns":[ID],"sessions":[],"direction":"incoming","kind":null,
            "limit":200,"offset":0}}}),
        json!({"Session":{"MarkRead":{"session":ID,"completed_at":42}}}),
        json!({"CachedImages":["a"]}),
        json!({"Session":{"CreateSession":{"uuid":ID,"cwd":"/w","project":null,"parent_uuid":ID,
            "backend":"p","options":{},"title":null,"stage":null,"links":{},"conversation":null,"prepare":true}}}),
        json!({"Session":{"CreateSession":{"uuid":ID,"cwd":"/w","project":null,"parent_uuid":null,
            "backend":"p","options":{},"title":null,"stage":"settled","links":{},"conversation":null,"prepare":false}}}),
        json!({"Session":{"PromoteSession":{"session":ID}}}),
        json!({"Session":{"Submit":{"session":ID,"text":"hi","origin":null}}}),
        json!({"Steer":{"session":ID,"run":2,"text":"go","origin":null}}),
        json!({"Interrupt":{"session":ID,"run":2}}),
        json!({"RespondRequest":{"session":ID,"run":2,
            "request":"r","action":"yes","text":null}}),
        json!({"Session":{"SetBackend":{"session":ID,"remember":false,"backend":"p","options":{}}}}),
        json!({"Session":{"SetTitle":{"session":ID,"title":"work"}}}),
        json!({"Session":{"SetStage":{"session":ID,"stage":null}}}),
        json!({"Session":{"SetLink":{"session":ID,"key":"k","value":null}}}),
        json!({"Session":{"MoveSession":{"session":ID,"cwd":"/w"}}}),
        json!({"Session":{"MoveSession":{"session":ID,"cwd":"/w","project":"/p"}}}),
        json!({"Session":{"DeleteSession":{"session":ID}}}),
        json!({"Session":{"PrepareCheckout":{"session":ID}}}),
        json!("ListProjects"),
        json!({"ResolvePath":"/w"}),
    ] {
        golden::<ClientRequest>(request);
    }
    #[cfg(unix)]
    {
        golden::<ClientRequest>(json!({"ResolvePath":[47,255]}));
        golden::<ClientRequest>(json!({"Session":{"CreateSession":{"uuid":ID,
            "cwd":[47,255],"project":[47,254],"parent_uuid":null,
            "backend":"p","options":{},"title":null,"stage":null,"links":{},
            "conversation":null,"prepare":false
        }}}));
    }
    golden::<DaemonEvent>(json!({"Reply":{"id":7,"result":{"Err":"missing"}}}));
}

#[test]
fn snapshots_and_live_events_do_not_transfer_draft_recovery() {
    let mut author = Workspace::default();
    let id = author.create("/w".into());
    author.set_draft(id, "go".into());
    let submission = author.submit(id).unwrap();
    let mut live = LiveTurn::submitted("p".into(), &submission);
    let at = json!({"session":0,"index":0});
    let expected = json!({"activity":0,"provider":"p","conversation":null,"outcome":null,
        "turn":{"id":at,"uuid":submission.turn_uuid,"prompt":"go","prompt_status":"Running","status":"Sending",
            "items":[],"requests":[],"origin":null,"provider_change":null,
            "activity":null,"notice":null,"progress":"sending"}
    });
    let mut legacy = expected.clone();
    legacy["turn"].as_object_mut().unwrap().remove("uuid");
    assert!(serde_json::from_value::<SharedLiveTurn>(legacy).is_err());
    let shared = SharedLiveTurn::from(LiveTurn::submitted("p".into(), &submission));
    assert_eq!(serde_json::to_value(&shared).unwrap(), expected);
    golden::<DaemonReply>(
        json!({"SessionSnapshot":{"session":ID,"queued_prompt":null,"turns":[
        {"prompt":"old","items":[],"outcome":"Completed"}],"live":expected,"has_older":true}}),
    );
    golden::<DaemonEvent>(
        json!({"AgentEvent":[ID,{"Turn":{"run":at,"change":{"Finished":"Completed"}}}]}),
    );

    golden::<DaemonEvent>(
        json!({"AgentEvent":[ID,{"Turn":{"run":at,"change":{"Finished":"Completed"},"duration_ms":154000}}]}),
    );

    let mut viewer = Workspace::default();
    let other = viewer.create("/w".into());
    viewer.set_draft(other, "private".into());
    let run = shared.adopt(&mut viewer, other).unwrap();
    viewer.apply(AgentEvent::turn(
        run,
        Change::Finished(Outcome::Failed("no".into())),
    ));
    assert_eq!(viewer.get(other).unwrap().draft, "private");

    live.apply(Change::Started(ConversationRef {
        provider: "p".into(),
        native_id: "n".into(),
    }));
    golden::<DaemonEvent>(
        json!({"TurnSteered":{"session":ID,"run":0,"text":"steer","origin":null}}),
    );
    live.request(&Action::Steer {
        run: submission.run,
        text: "steer".into(),
        origin: None,
    });
    let shared: SharedLiveTurn =
        serde_json::from_value(serde_json::to_value(live).unwrap()).unwrap();
    assert_eq!(
        serde_json::to_value(&shared).unwrap()["turn"]["steering_item"],
        json!("naive:steer:0")
    );
    viewer.set_draft(other, "steer".into());
    let run = shared.adopt(&mut viewer, other).unwrap();
    assert_eq!(run.index, 1);
    assert_eq!(viewer.get(other).unwrap().draft, "steer");
    viewer.apply(AgentEvent::turn(run, Change::Steered(Err("no".into()))));
    assert_eq!(viewer.get(other).unwrap().draft, "steer");
}

#[test]
fn terminal_attachment_orders_output_resize_and_exit() {
    for request in [
        json!({"OpenTerminal":{"cwd":"/w","argv":[],"cols":80,"rows":24,"pixel_width":720,"pixel_height":432}}),
        json!({"AttachTerminal":1}),
        json!({"DetachTerminal":1}),
        json!({"TerminalInput":{"id":1,"len":1}}),
        json!({"TerminalResize":{"id":1,"cols":80,"rows":24,"pixel_width":720,"pixel_height":432}}),
        json!({"CloseTerminal":1}),
    ] {
        golden::<ClientRequest>(request);
    }
    let DaemonReply::TerminalOpened(snapshot) = golden(json!({"TerminalOpened":{
        "terminal":{"id":1,"cwd":"/w","title":"sh","cols":80,"rows":24,"pixel_width":720,"pixel_height":432},
        "len":2,"next_seq":42,"exited":false,"status":null
    }})) else {
        panic!()
    };
    let mut header = serde_json::to_value(&snapshot).unwrap();
    for len in [0, frame::LIMIT] {
        header["len"] = json!(len);
        golden::<DaemonReply>(json!({"TerminalOpened":header}));
        golden::<DaemonEvent>(json!({"TerminalReset":header}));
    }
    header["len"] = json!(TerminalSnapshot::MAX_REPLAY + 1);
    assert!(serde_json::from_value::<DaemonEvent>(json!({"TerminalReset":header})).is_err());
    assert!(serde_json::from_value::<DaemonReply>(json!({"TerminalOpened":header})).is_err());
    for (event, included) in [
        (json!({"TerminalOutput":{"id":1,"seq":40,"len":2}}), true),
        (json!({"TerminalOutput":{"id":2,"seq":40,"len":2}}), false),
        (
            json!({"TerminalResized":{"id":1,"seq":41,"cols":80,"rows":24,"pixel_width":720,"pixel_height":432}}),
            true,
        ),
        (
            json!({"TerminalResized":{"id":1,"seq":42,"cols":90,"rows":26,"pixel_width":900,"pixel_height":520}}),
            false,
        ),
        (json!({"TerminalOutput":{"id":1,"seq":43,"len":1}}), false),
    ] {
        assert_eq!(snapshot.includes_event(&golden(event)), included);
    }
    for status in [json!({"Code":9}), json!({"Signal":"SIGTERM"}), json!(null)] {
        let exit = golden(json!({"TerminalExited":{"id":1,"seq":44,"status":status}}));
        assert!(!snapshot.includes_event(&exit));
        let late: TerminalSnapshot = golden(json!({
            "terminal":snapshot.terminal,"len":2,"next_seq":45,"exited":true,"status":status
        }));
        assert!(late.includes_event(&exit));
        let DaemonEvent::TerminalExited { status, .. } = exit else {
            panic!()
        };
        assert_eq!(late.status, status);
    }
    golden::<DaemonEvent>(json!({"TerminalTitle":{"id":1,"title":"sh"}}));
}

#[test]
fn raw_payloads_are_bounded_and_leave_the_next_frame_intact() {
    let len = 1 << 20;
    let event = DaemonEvent::TerminalOutput { id: 1, seq: 1, len };
    let mut bytes = frame::encode(&event).unwrap();
    assert!(bytes.len() < 100);
    bytes.extend((0..len).map(|i| i as u8));
    bytes.extend(
        frame::encode(&DaemonEvent::TerminalOutput {
            id: 1,
            seq: 2,
            len: 2,
        })
        .unwrap(),
    );
    bytes.extend([0, 255]);
    let mut input = bytes.as_slice();
    let Some(DaemonEvent::TerminalOutput { len, .. }) = frame::decode(&mut input).unwrap() else {
        panic!()
    };
    let mut partial = &input[..len as usize - 1];
    assert!(frame::payload(&mut partial, len).unwrap().is_none());
    assert_eq!(partial.len(), len as usize - 1);
    let output = frame::payload(&mut input, len).unwrap().unwrap();
    assert_eq!(output.len(), 1 << 20);
    assert_eq!(output.last(), Some(&255));
    let Some(DaemonEvent::TerminalOutput { len, .. }) = frame::decode(&mut input).unwrap() else {
        panic!()
    };
    assert_eq!(
        frame::payload(&mut input, len).unwrap(),
        Some(&[0, 255][..])
    );
    assert!(input.is_empty());
    assert!(frame::payload(&mut input, frame::LIMIT + 1).is_err());
    assert_eq!(frame::payload(&mut input, 0).unwrap(), Some(&[][..]));
}

#[test]
fn plugins_use_the_same_messages_both_ways() {
    for message in [
        json!({"PluginEvent":{"topic":"example"}}),
        json!({"PluginEvent":{"topic":"example","payload":null}}),
        json!({"PluginEvent":{"topic":"example","payload":[1,2]}}),
        json!({"PluginRequest":{"id":2,"method":"example.list"}}),
        json!({"PluginRequest":{"id":2,"method":"example.list","payload":null}}),
        json!({"PluginRequest":{"id":2,"method":"example.list","payload":{}}}),
        json!({"PluginReply":{"id":2,"result":"Empty"}}),
        json!({"PluginReply":{"id":2,"result":{"Binary":{"payload":{"image":null},"bytes":[{"path":["image"],"base64":"AP8="}]}}}}),
        json!({"PluginReply":{"id":2,"result":{"Ok":null}}}),
        json!({"PluginReply":{"id":2,"result":{"Err":"failed"}}}),
        json!({"PluginReply":{"id":2,"result":{"Err":"Nothing answers demo"},"unhandled":true}}),
        json!({"PluginReply":{"id":2,"result":{"Ok":[{"key":"v"}]}}}),
    ] {
        golden::<ClientFrame>(json!({"Plugin":message}));
        golden::<DaemonEvent>(json!({"Plugin":message}));
    }
}

#[test]
fn partial_and_coalesced_frames_with_raw_image_bytes() {
    let image: DaemonEvent = golden(json!({"Image":{"key":"a","original":[1,1],
        "size":[1,1],"rgba":"samples","dimensions":[1,1],"png":2,"source":1}}));
    let mut bytes = frame::encode(&image).unwrap();
    assert_eq!(bytes[..4], ((bytes.len() - 4) as u32).to_be_bytes());
    for end in 0..bytes.len() {
        let mut input = &bytes[..end];
        assert!(frame::decode::<DaemonEvent>(&mut input).unwrap().is_none());
        assert_eq!(input.len(), end);
    }
    bytes.extend([0, 255, 3]);
    bytes.extend(frame::encode(&DaemonEvent::CheckImages(vec![])).unwrap());
    let mut input = bytes.as_slice();
    let Some(DaemonEvent::Image(mut header)) = frame::decode(&mut input).unwrap() else {
        panic!()
    };
    assert!(frame::image(&mut &input[..2], &header).unwrap().is_none());
    assert_eq!(
        frame::image(&mut input, &header).unwrap(),
        Some((&[0, 255][..], &[3][..]))
    );
    assert!(matches!(
        frame::decode(&mut input).unwrap(),
        Some(DaemonEvent::CheckImages(_))
    ));
    assert!(input.is_empty());
    header.png = u32::MAX;
    assert!(frame::image(&mut input, &header).is_err());
    assert!(frame::decode::<ClientFrame>(&mut &[255; 4][..]).is_err());
    assert!(frame::decode::<ClientFrame>(&mut &[0, 0, 0, 1, b'?'][..]).is_err());
}

#[test]
fn relation_queries_without_a_page_use_the_first_one() {
    let query = json!({"turns":[ID],"sessions":[],"direction":"both","kind":null});
    let query: naive_core::RelationQuery = serde_json::from_value(query).unwrap();
    let expected = naive_core::RelationQuery {
        turns: vec![naive_core::Uuid::nil()],
        ..Default::default()
    };
    assert_eq!(query, expected);
}

#[test]
fn a_full_page_of_the_largest_relations_fits_in_one_frame() {
    use naive_core::{NewRelation, RelationQuery, TurnRelation, Uuid};
    let nested = (1..NewRelation::MAX_DEPTH).fold(json!(["x"]), |inner, _| json!([inner]));
    let padding = NewRelation::MAX_DATA - nested.to_string().len();
    let data = nested.to_string().replace('x', &"x".repeat(padding + 1));
    let new = NewRelation {
        from: Uuid::max(),
        to: Uuid::max(),
        kind: "\u{1}".repeat(NewRelation::MAX_KIND),
        data: Some(serde_json::from_str(&data).unwrap()),
    };
    assert_eq!(new.data_json(), Ok(Some(data)));
    let relation = TurnRelation {
        from_turn: new.from,
        from_session: Uuid::max(),
        to_turn: new.to,
        to_session: Uuid::max(),
        kind: new.kind,
        data: new.data,
        created_at: i64::MIN,
    };
    let page = vec![relation; RelationQuery::MAX_LIMIT];
    let reply = DaemonEvent::Reply {
        id: u64::MAX,
        result: Ok(DaemonReply::TurnRelations(page)),
    };
    let bytes = frame::encode(&reply).unwrap();
    let Some(DaemonEvent::Reply {
        result: Ok(DaemonReply::TurnRelations(page)),
        ..
    }) = frame::decode(&mut &bytes[..]).unwrap()
    else {
        panic!()
    };
    assert_eq!(page.len(), RelationQuery::MAX_LIMIT);
}

#[test]
#[cfg(unix)]
fn control_capability_preserves_non_unicode_paths() {
    use std::os::unix::ffi::OsStrExt;
    let caps: WorkspaceCapabilities = golden(
        json!({"control":[47,255],"remote":false,"sync_history":true,"search_turns":true,"turn_relations":true}),
    );
    assert_eq!(caps.control.unwrap().0.as_os_str().as_bytes(), b"/\xff");
}
