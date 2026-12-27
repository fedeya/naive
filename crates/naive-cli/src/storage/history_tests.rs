use super::*;
use naive_client::{
    Effect, HistoricalTurn, ItemInfo, ItemSnapshot, ItemStatus, LiveTurn, NewSession, Outcome,
};

fn thread(name: &str) -> ConversationRef {
    ConversationRef {
        provider: name.into(),
        native_id: format!("{name}-thread"),
    }
}

fn step(local: &mut LocalWorkspace, run: RunId, change: Change) {
    let msg = Msg::Agent(AgentEvent::turn(run, change));
    let runs = boundaries(&local.app, &msg);
    let update = local.app.update(msg);
    if !runs.is_empty() {
        local.saves.record(&local.app, runs);
    } else {
        assert!(!update.persist);
    }
}

fn start(local: &mut LocalWorkspace, id: SessionId, name: &str, prompt: &str) -> LiveTurn {
    local
        .app
        .workspace_mut()
        .set_backend(id, name.into(), false);
    let Effect::Agent(Action::Submit(submission)) =
        local.app.submit_shared(id, prompt.into(), None)
    else {
        panic!()
    };
    let mut live = LiveTurn::submitted(name.into(), &submission);
    let change = Change::Started(thread(name));
    live.apply(change.clone());
    step(local, submission.run, change);
    live
}

fn finish(local: &mut LocalWorkspace, run: RunId) {
    step(
        local,
        run,
        Change::Item(ItemSnapshot {
            id: "item".into(),
            info: ItemInfo::message(ItemStatus::Running),
            text: None,
        }),
    );
    step(
        local,
        run,
        Change::Delta {
            item: "item".into(),
            text: "reply".into(),
        },
    );
    step(local, run, Change::Finished(Outcome::Completed));
}

async fn close(local: LocalWorkspace) {
    drop(local.saves);
    local.writer.await.unwrap().unwrap();
}

async fn page(
    local: &mut LocalWorkspace,
    loads: &mut Loads,
    action: Action,
    expected: &[(&str, Option<&str>, &str, Option<&str>)],
) {
    assert!(local.saves.read(&local.app, &action));
    let mut responses = expected.iter();
    loop {
        let Some(event) = local.synced.recv().await else {
            panic!("writer stopped")
        };
        let SyncEvent::History(load) = event else {
            continue;
        };
        let msg = match loads.advance(&local.app, *load) {
            Route::Message(msg) => msg,
            Route::Provider(Action::LoadHistory {
                session,
                conversation,
                cursor,
                ..
            }) => {
                let &(name, token, prompt, older) =
                    responses.next().expect("unexpected provider history call");
                assert_eq!(conversation, thread(name));
                assert_eq!(cursor.as_deref(), token);
                let msg = Msg::Agent(AgentEvent::History {
                    session,
                    conversation,
                    older: older.map(str::to_owned),
                    result: Ok(vec![HistoricalTurn {
                        provider_change: None,
                        notice: None,
                        prompt: prompt.into(),
                        items: vec![],
                        outcome: Outcome::Completed,
                        duration_ms: None,
                    }]),
                });
                let Route::Message(msg) = loads.provider(&local.app, &local.saves, msg) else {
                    panic!()
                };
                msg
            }
            _ => panic!(),
        };
        if matches!(msg, Msg::Wake) {
            continue;
        }
        assert!(matches!(msg, Msg::Stored(StoredPage { failed: None, .. })));
        local.app.update(msg);
        assert!(responses.next().is_none());
        return;
    }
}

#[tokio::test]
async fn adopted_turn_and_provider_switches_reopen_without_provider_calls() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    local.app.open("/work".into());
    let id = local.app.current().unwrap().id;
    let live = start(&mut local, id, "codex", "first");
    close(local).await;
    let mut local = open(dir.path()).await.unwrap();
    let run = local.app.adopt(id, live).unwrap();
    local.saves.adopted(&local.app);
    let mut loads = Loads::default();
    let request = local.app.workspace_mut().load_history(id).unwrap();
    page(&mut local, &mut loads, request, &[]).await;
    finish(&mut local, run);
    for (provider, prompt) in [("claude", "second"), ("codex", "third")] {
        let run = start(&mut local, id, provider, prompt).run();
        finish(&mut local, run);
    }
    close(local).await;
    let mut local = open(dir.path()).await.unwrap();
    let request = local.app.workspace_mut().load_recent(id, 2).unwrap();
    page(&mut local, &mut loads, request, &[]).await;
    assert_eq!(local.app.current().unwrap().turns.len(), 2);
    let request = local.app.workspace_mut().load_older(id).unwrap();
    page(&mut local, &mut loads, request, &[]).await;
    let s = local.app.current().unwrap();
    assert!(!s.has_older());
    assert_eq!(
        s.turns
            .iter()
            .map(|t| t.prompt.as_str())
            .collect::<Vec<_>>(),
        ["first", "second", "third"]
    );
    assert!(s.turns.iter().all(|t| t.items[0].text == "reply"));
    assert_eq!(s.turns[0].provider_change, None);
    assert_eq!(
        s.turns[1].provider_change,
        Some(("codex".into(), "claude".into()))
    );
    assert_eq!(
        s.turns[2].provider_change,
        Some(("claude".into(), "codex".into()))
    );
    close(local).await;
}

#[tokio::test]
async fn import_resumes_below_native_turns_and_stops_at_exhaustion() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    let (id, Effect::Agent(action)) = local
        .app
        .create_shared(
            "/work".into(),
            NewSession {
                conversation: Some(thread("codex")),
                ..Default::default()
            },
            None,
        )
        .unwrap()
    else {
        panic!()
    };
    let mut loads = Loads::default();
    page(
        &mut local,
        &mut loads,
        action,
        &[("codex", None, "middle", Some("cursor"))],
    )
    .await;
    let run = start(&mut local, id, "claude", "new").run();
    finish(&mut local, run);
    close(local).await;
    let mut local = open(dir.path()).await.unwrap();
    let request = local.app.workspace_mut().load_recent(id, 2).unwrap();
    page(&mut local, &mut loads, request, &[]).await;
    let request = local.app.workspace_mut().load_older(id).unwrap();
    page(
        &mut local,
        &mut loads,
        request,
        &[("codex", Some("cursor"), "old", None)],
    )
    .await;
    close(local).await;
    let mut local = open(dir.path()).await.unwrap();
    let Effect::Agent(request) = local.app.load_history(id) else {
        panic!()
    };
    page(&mut local, &mut loads, request, &[]).await;
    let s = local.app.current().unwrap();
    assert!(!s.has_older());
    assert_eq!(
        s.turns
            .iter()
            .map(|t| t.prompt.as_str())
            .collect::<Vec<_>>(),
        ["old", "middle", "new"]
    );
    close(local).await;
}

#[tokio::test]
async fn repeated_provider_segments_resume_after_each_reopen() {
    use naive_client::Segment;
    let dir = tempfile::tempdir().unwrap();
    let mut initial = App::default();
    let id = initial.workspace_mut().restore(
        "/work".into(),
        naive_core::Record {
            previous_conversations: vec![
                Segment {
                    conversation: thread("codex"),
                    end: 1,
                },
                Segment {
                    conversation: thread("claude"),
                    end: 2,
                },
            ],
            conversation: Some(thread("codex")),
            activity: 3,
            ..naive_core::Record::new()
        },
    );
    let mut store = Store::open(dir.path()).await.unwrap();
    store
        .save(&SavedState::default(), &initial.saved_state())
        .await
        .unwrap();
    drop(store);
    for (i, response) in [
        ("codex", None, "last", Some("earlier")),
        ("claude", None, "middle", None),
        ("codex", Some("earlier"), "first", None),
    ]
    .into_iter()
    .enumerate()
    {
        let mut local = open(dir.path()).await.unwrap();
        let mut loads = Loads::default();
        let request = local.app.workspace_mut().load_recent(id, i + 1).unwrap();
        page(&mut local, &mut loads, request, &[response]).await;
        let s = &local.app.sessions()[id.index()];
        assert_eq!(s.turns.len(), i + 1);
        assert_eq!(s.turns[0].prompt, response.2);
        assert_eq!(s.has_older(), i < 2);
        assert_eq!(s.turns[0].provider_change.is_some(), i < 2);
        close(local).await;
    }
}

#[tokio::test]
async fn another_clients_lock_allows_reading_but_blocks_backfill() {
    let dir = tempfile::tempdir().unwrap();
    let mut owner = open(dir.path()).await.unwrap();
    let (id, _) = owner
        .app
        .create_shared(
            "/work".into(),
            NewSession {
                conversation: Some(thread("codex")),
                background: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
    owner.saves.queue(&owner.app);
    assert!(matches!(
        owner.synced.recv().await,
        Some(SyncEvent::Committed(_))
    ));
    let mut reader = open(dir.path()).await.unwrap();
    let mut loads = Loads::default();
    let request = reader.app.workspace_mut().load_history(id).unwrap();
    page(
        &mut reader,
        &mut loads,
        request,
        &[("codex", None, "latest", Some("next"))],
    )
    .await;
    let request = reader.app.workspace_mut().load_older(id).unwrap();
    page(
        &mut reader,
        &mut loads,
        request,
        &[("codex", Some("next"), "first", None)],
    )
    .await;
    assert_eq!(reader.app.sessions()[id.index()].turns.len(), 2);
    close(reader).await;
    let request = owner.app.workspace_mut().load_history(id).unwrap();
    page(
        &mut owner,
        &mut Loads::default(),
        request,
        &[("codex", None, "latest", None)],
    )
    .await;
    close(owner).await;
}
