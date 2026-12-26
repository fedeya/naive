//! Run the Claude Code adapter with real processes, but without an account.
#![cfg(unix)]
use naive_backend::{Event, Host, Registry};
use naive_core::{
    Action, AgentEvent, ConversationRef, ItemStatus, OptionSpec, Outcome, Record, SessionId,
    Status, Workspace,
};
use std::path::Path;
use tokio::{
    sync::mpsc,
    time::{Duration, Instant, timeout},
};

const SAVED: &str = "0f7dd6d8-1111-4222-8333-444455556666";

/// The bundled adapter with another program and configuration directory.
fn start(dir: &Path) -> (Host, mpsc::Receiver<Event>) {
    let module = format!(
        r#"
        local getenv = os.getenv
        os.getenv = function(name)
          if name == "CLAUDE_CONFIG_DIR" then return [[{}]] end
          return getenv(name)
        end
        local adapter = require("naive.backends.claude")
        adapter.program = [[{}/tests/fixtures/claude.sh]]
        return adapter
        "#,
        dir.display(),
        env!("CARGO_MANIFEST_DIR"),
    );
    std::fs::write(dir.join("local.lua"), module).unwrap();
    let lua = mlua::Lua::new();
    lua.load("naive = { g = {} }").exec().unwrap();
    Registry::install(&lua).unwrap();
    let package = lua.globals().get::<mlua::Table>("package").unwrap();
    package.set("path", dir.join("?.lua")).unwrap();
    lua.load("naive.backends.register('claude', 'local')")
        .exec()
        .unwrap();
    Host::new(Registry::finish(&lua).unwrap())
}

async fn next(events: &mut mpsc::Receiver<Event>) -> Event {
    let event = timeout(Duration::from_secs(10), events.recv()).await;
    event.expect("the backend stopped answering").unwrap()
}

async fn turn(
    ws: &mut Workspace,
    host: &mut Host,
    events: &mut mpsc::Receiver<Event>,
    id: SessionId,
    text: &str,
) {
    ws.set_draft(id, text.into());
    host.send("claude", Action::Submit(ws.submit(id).unwrap()))
        .unwrap();
    while ws.get(id).unwrap().active_turn().is_some() {
        if let Event::Agent(event) = next(events).await {
            assert!(ws.apply(event));
        }
    }
}

#[tokio::test]
async fn each_conversation_runs_in_its_directory_and_recovers_from_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let (mut host, mut events) = start(dir.path());
    let mut ws = Workspace::default();
    let ids = ["a", "b"].map(|name| {
        let path = dir.path().join(name);
        std::fs::create_dir(&path).unwrap();
        ws.open(path.canonicalize().unwrap())
    });
    for id in ids {
        turn(&mut ws, &mut host, &mut events, id, "hello").await;
        let session = ws.get(id).unwrap();
        let reply = &session.latest().unwrap().items[0].text;
        assert_eq!(reply, &format!("in {}", session.directory.display()));
    }
    turn(&mut ws, &mut host, &mut events, ids[0], "crash").await;
    let status = &ws.get(ids[0]).unwrap().latest().unwrap().status;
    assert_eq!(
        status,
        &Status::Finished(Outcome::Failed("it broke".into()))
    );
    turn(&mut ws, &mut host, &mut events, ids[0], "hello again").await;
    let status = &ws.get(ids[0]).unwrap().latest().unwrap().status;
    assert_eq!(status, &Status::Finished(Outcome::Completed));

    let missing = ws.open(dir.path().join("missing"));
    turn(&mut ws, &mut host, &mut events, missing, "hello").await;
    let status = &ws.get(missing).unwrap().latest().unwrap().status;
    assert!(
        matches!(status, Status::Finished(Outcome::Failed(reason)) if reason.contains("missing · "))
    );

    // A program that ignores a polite request cannot delay the exit for long.
    ws.set_draft(ids[1], "hang".into());
    host.send("claude", Action::Submit(ws.submit(ids[1]).unwrap()))
        .unwrap();
    while ws.get(ids[1]).unwrap().latest().unwrap().status == Status::Sending {
        if let Event::Agent(event) = next(&mut events).await {
            ws.apply(event);
        }
    }
    let begun = Instant::now();
    drop(events);
    timeout(Duration::from_secs(8), host.shutdown())
        .await
        .expect("the process survived");
    assert!(begun.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn options_come_from_the_cli_and_the_user_settings() {
    let dir = tempfile::tempdir().unwrap();
    let (mut host, mut events) = start(dir.path());
    host.connect("claude").unwrap();
    let options = loop {
        if let Event::Options(_, options) = next(&mut events).await {
            break options;
        }
    };
    let [model, permissions] = &options[..] else {
        panic!("{options:?}")
    };
    let ids =
        |spec: &OptionSpec| -> Vec<String> { spec.choices.iter().map(|c| c.id.clone()).collect() };
    assert_eq!(
        (ids(model), model.default.as_str()),
        (vec!["big".into(), "small".into()], "big")
    );
    let effort = &model.choices[0].options[0];
    assert_eq!(
        (ids(effort), effort.default.as_str()),
        (vec!["default".into(), "low".into(), "high".into()], "high")
    );
    assert!(model.choices[1].options.is_empty());
    assert_eq!(
        (permissions.default.as_str(), ids(permissions)[0].as_str()),
        ("plan", "read-only")
    );
    drop(events);
    host.shutdown().await;
}

/// Open the saved conversation again and tell how its third turn ended.
async fn restored(
    ws: &mut Workspace,
    host: &mut Host,
    events: &mut mpsc::Receiver<Event>,
) -> Outcome {
    let conversation = Some(ConversationRef {
        provider: "claude".into(),
        native_id: SAVED.into(),
    });
    let record = Record {
        conversation,
        ..Default::default()
    };
    let id = ws.restore("/app".into(), record);
    ws.restore_window(id, 0);
    host.send("claude", ws.load_history(id).unwrap()).unwrap();
    loop {
        if let Event::Agent(AgentEvent::History { result, .. }) = next(events).await {
            break result.unwrap().remove(2).outcome;
        }
    }
}

#[tokio::test]
async fn a_restored_error_hides_the_private_values_of_an_earlier_turn() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("projects/-app");
    std::fs::create_dir_all(&project).unwrap();
    let saved = include_str!("fixtures/claude-history.jsonl");
    let refused = saved.replace("Usage limit reached", "401 for synthetic-key");
    std::fs::write(project.join(format!("{SAVED}.jsonl")), refused).unwrap();
    let (mut host, mut events) = start(dir.path());
    let mut ws = Workspace::default();
    // A worker without a turn knows no values, so this is what was stored.
    let shown = restored(&mut ws, &mut host, &mut events).await;
    assert_eq!(shown, Outcome::Failed("401 for synthetic-key".into()));
    let other = ws.open(dir.path().canonicalize().unwrap());
    ws.set_draft(other, "hello".into());
    let mut submission = ws.submit(other).unwrap();
    submission.integration = Some(Box::new(serde_json::json!({"servers":{
        "docs":{"url":"https://example.com/mcp","headers":{"Authorization":"Bearer synthetic-key"}},
    }})));
    host.send("claude", Action::Submit(submission)).unwrap();
    while ws.get(other).unwrap().active_turn().is_some() {
        if let Event::Agent(event) = next(&mut events).await {
            ws.apply(event);
        }
    }
    let shown = restored(&mut ws, &mut host, &mut events).await;
    assert_eq!(shown, Outcome::Failed("401 for [private]".into()));
}

#[tokio::test]
async fn history_reads_what_claude_code_saved() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("projects/-app");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join(format!("{SAVED}.jsonl")),
        include_str!("fixtures/claude-history.jsonl"),
    )
    .unwrap();
    let (mut host, mut events) = start(dir.path());
    let mut ws = Workspace::default();
    let mut load = async |native_id: &str| {
        let conversation = Some(ConversationRef {
            provider: "claude".into(),
            native_id: native_id.into(),
        });
        let id = ws.restore(
            "/app".into(),
            Record {
                conversation,
                ..Default::default()
            },
        );
        ws.restore_window(id, 0); // Decode the entire fixture.
        host.send("claude", ws.load_history(id).unwrap()).unwrap();
        loop {
            if let Event::Agent(AgentEvent::History { result, .. }) = next(&mut events).await {
                break result;
            }
        }
    };
    let turns = load(SAVED).await.unwrap();
    let prompts: Vec<_> = turns
        .iter()
        .map(|t| (t.prompt.as_str(), &t.outcome))
        .collect();
    assert_eq!(
        prompts,
        [
            ("change the notes", &Outcome::Completed),
            ("/review main", &Outcome::Interrupted),
            ("again", &Outcome::Failed("Usage limit reached".into())),
            ("cut off", &Outcome::Interrupted),
            ("/context", &Outcome::Completed),
            ("think", &Outcome::Interrupted),
        ]
    );
    let items: Vec<_> = turns[0]
        .items
        .iter()
        .map(|item| {
            let text = item.text.as_deref().unwrap_or_default();
            (item.id.as_str(), item.info.status, text)
        })
        .collect();
    assert_eq!(
        items,
        [
            ("m1:1", ItemStatus::Completed, "Reading"),
            (
                "t1",
                ItemStatus::Completed,
                "/app/notes.txt\n@@ -7,1 +7,1 @@\n-a\n+b"
            ),
            ("t2", ItemStatus::Declined, ""),
            ("steer", ItemStatus::Completed, "skip the build"),
            ("m2:thinking:1", ItemStatus::Completed, "Check the edit"),
            ("m2:1", ItemStatus::Completed, "Done"),
            ("m3:1", ItemStatus::Completed, "The build passed"),
            ("p1", ItemStatus::Completed, "First plan"),
            ("p2", ItemStatus::Completed, "Second plan"),
        ]
    );
    assert_eq!(turns[4].items[0].text.as_deref(), Some("## Usage"));
    assert_eq!(turns[5].items[0].info.kind, "thinking");
    // Neither a missing file nor an ID with shell syntax finds anything.
    for id in ["unknown", "'; echo /etc/hosts; '"] {
        assert!(load(id).await.unwrap_err().contains("no longer has"));
    }
    drop(events);
    host.shutdown().await;
}

#[tokio::test]
async fn claude_history_pages_across_blocks_at_human_prompts() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("projects/-app");
    std::fs::create_dir_all(&project).unwrap();
    let mut file = String::new();
    for n in 0..107 {
        file.push_str(&format!(r#"{{"type":"user","uuid":"u{n}","message":{{"content":"prompt {n}"}}}}
{{"type":"assistant","uuid":"a{n}","message":{{"id":"m{n}","content":[{{"type":"text","text":"{n}{}"}}]}}}}
{{"type":"user","uuid":"s{n}","promptSource":"system","message":{{"content":"notice"}}}}
{{"type":"system","uuid":"c{n}","subtype":"compact_boundary"}}
{{"type":"user","uuid":"summary{n}","isCompactSummary":true,"message":{{"content":"summary"}}}}
"#, "x".repeat(1500)));
    }
    std::fs::write(project.join(format!("{SAVED}.jsonl")), file).unwrap();
    let (mut host, mut events) = start(dir.path());
    let mut ws = Workspace::default();
    let id = ws.restore(
        "/app".into(),
        Record {
            conversation: Some(ConversationRef {
                provider: "claude".into(),
                native_id: SAVED.into(),
            }),
            ..Default::default()
        },
    );
    for count in (1..107).step_by(10).chain([107]) {
        let action = if count == 1 {
            ws.load_history(id)
        } else {
            ws.load_older(id)
        };
        host.send("claude", action.unwrap()).unwrap();
        loop {
            if let Event::Agent(event @ AgentEvent::History { .. }) = next(&mut events).await {
                assert!(ws.apply(event));
                break;
            }
        }
        let turns = &ws.get(id).unwrap().turns;
        assert_eq!(turns.len(), count);
        for (i, turn) in turns.iter().enumerate() {
            assert_eq!(turn.prompt, format!("prompt {}", 107 - count + i));
            assert_eq!(turn.items.len(), 2);
            assert_eq!(turn.items[1].info.kind, "compaction");
            assert_eq!(turn.items[1].id, format!("c{}", 107 - count + i));
        }
    }
    assert!(ws.load_older(id).is_none());
    drop(events);
    host.shutdown().await;
}

/// A pipe that a running agent inherits must not keep a reader waiting.
#[tokio::test]
async fn history_never_waits_for_agents_that_start_meanwhile() {
    let load = async |round: usize| {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("projects")).unwrap();
        let (mut host, mut events) = start(dir.path());
        let mut ws = Workspace::default();
        let id = ws.restore(
            "/app".into(),
            Record {
                conversation: Some(ConversationRef {
                    provider: "claude".into(),
                    native_id: format!("missing-{round}"),
                }),
                ..Default::default()
            },
        );
        // Connecting starts a program of its own next to this lookup.
        host.send("claude", ws.load_history(id).unwrap()).unwrap();
        while !matches!(
            next(&mut events).await,
            Event::Agent(AgentEvent::History { .. })
        ) {}
        host.shutdown().await;
    };
    for round in 0..10 {
        tokio::join!(load(round), load(round), load(round), load(round));
    }
}
