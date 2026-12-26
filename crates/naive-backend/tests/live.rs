//! Explicit opt-in smoke tests. Each one uses a signed-in local agent and real model turns.
use naive_backend::{Event, Host, Registry};
use naive_core::{Action, AgentEvent, Change, Outcome, Record, SessionId, Status, Workspace};
use std::time::Duration;
use tokio::{sync::mpsc, time::timeout};

#[tokio::test]
#[ignore = "runs three model turns and saves two threads in the current Codex profile"]
async fn codex_two_projects_and_followup() {
    two_projects_and_followup("codex", &[]).await;
}

#[tokio::test]
#[ignore = "runs three model turns and saves two conversations in the current Claude Code profile"]
async fn claude_two_projects_and_followup() {
    two_projects_and_followup("claude", &[("model", "haiku"), ("reasoning", "low")]).await;
}

#[tokio::test]
#[ignore = "runs three model turns and saves two sessions in the current OpenCode profile"]
async fn opencode_two_projects_and_followup() {
    two_projects_and_followup("opencode", &[]).await;
}

#[tokio::test]
#[ignore = "runs three model turns and saves two sessions in the current Antigravity profile"]
async fn antigravity_two_projects_and_followup() {
    two_projects_and_followup("antigravity", &[]).await;
}

async fn two_projects_and_followup(backend: &str, options: &[(&str, &str)]) {
    let root = tempfile::tempdir().unwrap();
    let mut workspace = Workspace::default();
    let [a, b] = ["a", "b"].map(|name| {
        let path = root.path().join(name);
        std::fs::create_dir(&path).unwrap();
        let id = workspace.open(path.canonicalize().unwrap());
        for (option, value) in options {
            workspace.set_option(id, (*option).into(), (*value).into());
        }
        id
    });
    let (mut host, mut stream) = start();
    for (session, text) in [
        (a, "Without tools, reply with only the word ORCHID."),
        (b, "Without tools, reply with only the word MAPLE."),
    ] {
        submit(&mut workspace, &mut host, backend, session, text);
    }
    drain(&mut workspace, &mut stream).await;
    assert_reply(&workspace, a, "ORCHID");
    assert_reply(&workspace, b, "MAPLE");
    drop(stream);
    host.shutdown().await;

    // Drop every live request and turn. Reconnect from durable references alone.
    let mut restored = Workspace::default();
    for old in workspace.sessions() {
        restored.restore(
            old.directory.clone(),
            Record {
                project: old.project.clone(),
                pending: false,
                draft: old.draft.clone(),
                conversation: old.conversation.clone(),
                previous_conversations: old.previous_conversations.clone(),
                provider_options: old.provider_options.clone(),
                title: old.title.clone(),
                activity: old.activity,
                summary: old.summary,
                updated_at: old.updated_at,
                options: old.options.clone(),
                backend: old.backend.clone(),
                uuid: Some(old.uuid),
                parent: old.parent,
                stage: None,
                links: Default::default(),
                context: None,
                deleted: false,
            },
        );
    }
    drop(workspace);
    let mut workspace = restored;
    let (mut host, mut stream) = start();
    for id in [b, a] {
        host.send(backend, workspace.load_history(id).unwrap())
            .unwrap();
    }
    for _ in 0..2 {
        let event = timeout(Duration::from_secs(60), agent(&mut stream))
            .await
            .unwrap();
        assert!(matches!(event, AgentEvent::History { result: Ok(_), .. }));
        assert!(workspace.apply(event));
    }
    assert_reply(&workspace, a, "ORCHID");
    assert_reply(&workspace, b, "MAPLE");
    let reference = workspace.get(a).unwrap().conversation.clone();
    submit(
        &mut workspace,
        &mut host,
        backend,
        a,
        "Without tools, repeat the word you replied with before. Only that word.",
    );
    drain(&mut workspace, &mut stream).await;
    assert_reply(&workspace, a, "ORCHID");
    assert_eq!(workspace.get(a).unwrap().conversation, reference);
    assert_eq!(workspace.get(a).unwrap().turns.len(), 2);
    assert_eq!(workspace.get(b).unwrap().turns.len(), 1);
    drop(stream);
    host.shutdown().await;
}

fn submit(workspace: &mut Workspace, host: &mut Host, backend: &str, id: SessionId, text: &str) {
    workspace.set_draft(id, text.into()).unwrap();
    host.send(backend, Action::Submit(workspace.submit(id).unwrap()))
        .unwrap();
}

async fn drain(workspace: &mut Workspace, stream: &mut mpsc::Receiver<Event>) {
    timeout(Duration::from_secs(100), async {
        let mut deltas = 0;
        while workspace
            .sessions()
            .iter()
            .any(|s| s.active_turn().is_some())
        {
            let event = agent(stream).await;
            let AgentEvent::Turn { run, change } = &event else {
                panic!("unexpected history")
            };
            match change {
                Change::Requested(_) => panic!("unexpected approval request"),
                Change::Delta { .. } => deltas += 1,
                Change::Finished(outcome) => eprintln!("{run:?} {outcome:?}"),
                Change::Notice(reason) => eprintln!("{reason}"),
                _ => {}
            }
            workspace.apply(event);
        }
        eprintln!("{deltas} text deltas");
    })
    .await
    .unwrap();
}

fn assert_reply(workspace: &Workspace, session: SessionId, expected: &str) {
    let turn = workspace.get(session).unwrap().latest().unwrap();
    assert_eq!(turn.status, Status::Finished(Outcome::Completed));
    assert!(
        turn.items.last().is_some_and(|m| m.text.contains(expected)),
        "Unexpected response in {session:?}"
    );
}

fn start() -> (Host, mpsc::Receiver<Event>) {
    let lua = mlua::Lua::new();
    lua.load("naive = { g = {} }").exec().unwrap();
    Registry::install(&lua).unwrap();
    Host::new(Registry::finish(&lua).unwrap())
}

async fn agent(stream: &mut mpsc::Receiver<Event>) -> AgentEvent {
    loop {
        match stream.recv().await.expect("agent disconnected") {
            Event::Agent(event) => return event,
            Event::Capabilities(..) | Event::Options(..) => continue,
            Event::Disconnected(_, reason) => panic!("{reason}"),
        }
    }
}
