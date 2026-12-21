//! Explicit opt-in smoke test. Uses a signed-in local Codex and real model turns.
use naive_core::{Action, AgentEvent, Change, Outcome, SessionId, Status, Workspace};
use std::time::Duration;
use tokio::{sync::mpsc, time::timeout};

#[tokio::test]
#[ignore = "runs three model turns and saves two threads in the current Codex profile"]
async fn two_projects_and_followup() {
    let root = tempfile::tempdir().unwrap();
    let mut workspace = Workspace::default();
    let [a, b] = ["a", "b"].map(|name| {
        let path = root.path().join(name);
        std::fs::create_dir(&path).unwrap();
        workspace.open(path.canonicalize().unwrap())
    });
    let (tx, rx) = mpsc::channel(8);
    let (events, mut stream) = mpsc::channel(128);
    let worker = tokio::spawn(naive_codex::run(rx, events));
    for (session, text) in [
        (a, "Without tools, reply with only the word ORCHID."),
        (b, "Without tools, reply with only the word MAPLE."),
    ] {
        submit(&mut workspace, &tx, session, text).await;
    }
    drain(&mut workspace, &mut stream).await;
    assert_reply(&workspace, a, "ORCHID");
    assert_reply(&workspace, b, "MAPLE");
    drop(tx);
    worker.await.unwrap().unwrap();

    // Drop every live request and turn. Reconnect from durable references alone.
    let mut restored = Workspace::default();
    for old in workspace.sessions() {
        restored.restore(
            old.directory.clone(),
            old.draft.clone(),
            old.conversation.clone(),
            old.title.clone(),
        );
    }
    drop(workspace);
    let mut workspace = restored;
    let (tx, rx) = mpsc::channel(8);
    let (events, mut stream) = mpsc::channel(128);
    let worker = tokio::spawn(naive_codex::run(rx, events));
    for id in [b, a] {
        tx.send(workspace.load_history(id).unwrap()).await.unwrap();
    }
    for _ in 0..2 {
        let event = timeout(Duration::from_secs(60), stream.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(event, AgentEvent::History { result: Ok(_), .. }));
        assert!(workspace.apply(event));
    }
    assert_reply(&workspace, a, "ORCHID");
    assert_reply(&workspace, b, "MAPLE");
    let reference = workspace.get(a).unwrap().conversation.clone();
    submit(
        &mut workspace,
        &tx,
        a,
        "Without tools, repeat the word you replied with before. Only that word.",
    )
    .await;
    drain(&mut workspace, &mut stream).await;
    assert_reply(&workspace, a, "ORCHID");
    assert_eq!(workspace.get(a).unwrap().conversation, reference);
    assert_eq!(workspace.get(a).unwrap().turns.len(), 2);
    assert_eq!(workspace.get(b).unwrap().turns.len(), 1);
    drop(tx);
    worker.await.unwrap().unwrap();
}

async fn submit(workspace: &mut Workspace, tx: &mpsc::Sender<Action>, id: SessionId, text: &str) {
    workspace.set_draft(id, text.into()).unwrap();
    tx.send(Action::Submit(workspace.submit(id).unwrap()))
        .await
        .unwrap();
}

async fn drain(workspace: &mut Workspace, stream: &mut mpsc::Receiver<AgentEvent>) {
    timeout(Duration::from_secs(100), async {
        let mut deltas = 0;
        while workspace
            .sessions()
            .iter()
            .any(|s| s.active_turn().is_some())
        {
            let event = stream.recv().await.expect("App Server disconnected");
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
        turn.messages
            .last()
            .is_some_and(|m| m.text.contains(expected)),
        "Unexpected response in {session:?}"
    );
}
