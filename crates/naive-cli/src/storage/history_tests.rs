use super::*;
use naive_client::{
    Effect, HistoricalTurn, ItemInfo, ItemSnapshot, ItemStatus, LiveTurn, NewSession, Origin,
    Outcome,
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
    assert!(matches!(
        local.saves.read(&local.app, &action),
        ReadRoute::Queued
    ));
    deliver(local, loads, expected).await;
}

fn past(prompt: &str) -> HistoricalTurn {
    HistoricalTurn {
        provider_change: None,
        native_turn_id: None,
        prompt: prompt.into(),
        items: vec![],
        outcome: Outcome::Completed,
        duration_ms: None,
    }
}

async fn next(local: &mut LocalWorkspace, loads: &mut Loads) -> Route {
    loop {
        if let SyncEvent::History(load) = local.synced.recv().await.expect("storage writer") {
            let route = loads.advance(&local.app, &local.saves, load);
            if !matches!(route, Route::Message(Msg::Wake)) {
                return route;
            }
        }
    }
}

async fn deliver(
    local: &mut LocalWorkspace,
    loads: &mut Loads,
    expected: &[(&str, Option<&str>, &str, Option<&str>)],
) {
    let mut responses = expected.iter();
    loop {
        let msg = match next(local, loads).await {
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
                    result: Ok(prompt.split('|').map(past).collect()),
                });
                let Route::Message(msg) = loads.provider(&mut local.app, &local.saves, msg) else {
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
    local
        .app
        .workspace_mut()
        .set_backend(id, "codex".into(), false);
    let Effect::Agent(Action::Submit(mut submission)) =
        local.app.submit_shared(id, "first".into(), None)
    else {
        panic!()
    };
    submission.text = "rewritten by before_submit".into();
    let mut live = LiveTurn::submitted("codex".into(), &submission);
    live.apply(Change::Started(thread("codex")));
    step(&mut local, submission.run, Change::Started(thread("codex")));
    let first_uuid = live.uuid();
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
    assert_eq!(s.turns[0].uuid, first_uuid);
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
    for paginated in [true, false] {
        segments(paginated).await;
    }
}

async fn segments(paginated: bool) {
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
            meta: naive_core::SessionMeta {
                conversation: Some(thread("codex")),
                ..Default::default()
            },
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
        if paginated {
            ("codex", None, "last", Some("earlier"))
        } else {
            ("codex", None, "first|last", None)
        },
        ("claude", None, "middle", None),
        if paginated {
            ("codex", Some("earlier"), "first", None)
        } else {
            ("codex", None, "first|last|added", None)
        },
    ]
    .into_iter()
    .enumerate()
    {
        let mut local = open(dir.path()).await.unwrap();
        let mut loads = Loads::default();
        let request = local
            .app
            .workspace_mut()
            .load_recent(id, i + 1 + usize::from(!paginated && i > 0))
            .unwrap();
        page(&mut local, &mut loads, request, &[response]).await;
        let s = &local.app.sessions()[id.index()];
        assert_eq!(s.turns.len(), i + 1 + usize::from(!paginated && i > 0));
        assert_eq!(s.turns[0].prompt, ["last", "middle", "first"][i]);
        assert_eq!(s.has_older(), i < 2);
        assert_eq!(s.turns[0].provider_change.is_some(), i < 2);
        if i == 0 && !paginated {
            let run = start(&mut local, id, "codex", "added").run();
            finish(&mut local, run);
        }
        close(local).await;
    }
}

#[tokio::test]
async fn backfill_is_shared_even_while_another_client_owns_the_draft() {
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
    close(owner).await;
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
    let mut owner = open(dir.path()).await.unwrap();
    let request = owner.app.workspace_mut().load_history(id).unwrap();
    page(&mut owner, &mut Loads::default(), request, &[]).await;
    close(owner).await;
}

fn reply(
    local: &mut LocalWorkspace,
    loads: &mut Loads,
    session: SessionId,
    result: Result<Vec<HistoricalTurn>, String>,
) -> Msg {
    let msg = Msg::Agent(AgentEvent::History {
        session,
        conversation: thread("codex"),
        older: None,
        result,
    });
    let Route::Message(msg) = loads.provider(&mut local.app, &local.saves, msg) else {
        panic!()
    };
    msg
}

#[tokio::test]
async fn orphan_tail_is_reconciled_once_and_never_consumes_an_unrelated_reply() {
    for result in [
        Ok(vec![past("lost")]),
        Ok(vec![past("other")]),
        Err("offline".into()),
        Err("disconnected".into()),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut local = open(dir.path()).await.unwrap();
        local.app.open("/work".into());
        let id = local.app.current().unwrap().id;
        let key = start(&mut local, id, "codex", "lost").uuid();
        close(local).await;
        let mut local = open(dir.path()).await.unwrap();
        let mut loads = Loads::default();
        let action = local.app.workspace_mut().load_history(id).unwrap();
        assert!(matches!(
            local.saves.read(&local.app, &action),
            ReadRoute::Queued
        ));
        assert!(matches!(
            next(&mut local, &mut loads).await,
            Route::Provider(Action::LoadHistory {
                limit: 1,
                follow: false,
                cursor: None,
                ..
            })
        ));
        let found = result.as_ref().is_ok_and(|turns| turns[0].prompt == "lost");
        if result.as_ref().is_err_and(|e| e == "disconnected") {
            let Route::Message(msg) = loads.provider(
                &mut local.app,
                &local.saves,
                Msg::Disconnected("codex".into(), "offline".into()),
            ) else {
                panic!()
            };
            local.app.update(msg);
        } else {
            assert!(matches!(
                reply(&mut local, &mut loads, id, result),
                Msg::Wake
            ));
            deliver(&mut local, &mut loads, &[]).await;
        }
        assert_eq!(local.app.current().unwrap().activity, 1);
        close(local).await;
        let mut local = open(dir.path()).await.unwrap();
        let action = local.app.workspace_mut().load_recent(id, 0).unwrap();
        page(&mut local, &mut loads, action, &[]).await;
        let [turn] = local.app.current().unwrap().turns.as_slice() else {
            panic!()
        };
        assert_eq!(turn.uuid, key);
        assert_eq!(turn.prompt, "lost");
        assert_eq!(
            turn.status,
            Status::Finished(if found {
                Outcome::Completed
            } else {
                Outcome::Interrupted
            })
        );
        close(local).await;
    }
}

#[tokio::test]
async fn follow_refreshes_stored_rows_and_an_acknowledgement_lost_after_join_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    local.app.open("/work".into());
    let id = local.app.current().unwrap().id;
    let run = start(&mut local, id, "codex", "old").run();
    step(&mut local, run, Change::Notice("temporary".into()));
    assert!(
        local
            .app
            .current()
            .unwrap()
            .latest()
            .unwrap()
            .notice
            .is_some()
    );
    finish(&mut local, run);
    assert!(
        local
            .app
            .current()
            .unwrap()
            .latest()
            .unwrap()
            .notice
            .is_none()
    );
    let mut loads = Loads::default();
    for _ in 0..2 {
        let Effect::Agent(action) = local.app.follow_history(id) else {
            panic!()
        };
        assert!(matches!(
            local.saves.read(&local.app, &action),
            ReadRoute::Queued
        ));
        assert!(matches!(
            next(&mut local, &mut loads).await,
            Route::Provider(Action::LoadHistory {
                follow: true,
                cursor: None,
                ..
            })
        ));
        let msg = reply(
            &mut local,
            &mut loads,
            id,
            Ok(vec![past("old"), past("new")]),
        );
        local.app.update(msg);
        let s = local.app.current().unwrap();
        assert_eq!(s.turns.len(), 2);
        assert_eq!(s.turns[0].items[0].text, "reply");
        assert_eq!(s.turns[1].prompt, "new");
    }
    let Effect::Agent(action) = local.app.follow_history(id) else {
        panic!()
    };
    page(
        &mut local,
        &mut loads,
        action,
        &[("codex", None, "new", None)],
    )
    .await;
    let run = RunId {
        session: id,
        index: 1,
    };
    let mut live = LiveTurn::joined(run, thread("codex"), "joined".into());
    step(
        &mut local,
        run,
        Change::Joined(thread("codex"), "joined".into()),
    );
    let s = local.app.current().unwrap();
    assert_eq!(
        s.turns.iter().map(|turn| turn.id.index).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(s.provider_run(s.latest().unwrap().id), run);
    let uuid = s.latest().unwrap().uuid;
    live.identify(Some(uuid), None);
    finish(&mut local, run);
    live.apply(Change::Finished(Outcome::Completed));
    let activity = local.app.current().unwrap().activity;
    close(local).await;
    let mut local = open(dir.path()).await.unwrap();
    assert!(local.app.adopt(id, live).is_none());
    let action = local.app.workspace_mut().load_recent(id, 0).unwrap();
    page(&mut local, &mut loads, action, &[]).await;
    let s = local.app.current().unwrap();
    assert_eq!(s.activity, activity);
    assert_eq!(s.turns.len(), 3);
    assert_eq!(s.turns[2].uuid, uuid);
    close(local).await;
}

#[tokio::test]
async fn a_live_finish_while_the_provider_is_reading_is_not_imported_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    let (id, _) = local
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
    local.saves.queue(&local.app);
    close(local).await;
    let mut local = open(dir.path()).await.unwrap();
    let run = RunId::session(id);
    let live = LiveTurn::joined(run, thread("codex"), "live".into());
    let uuid = live.uuid();
    let mut live = live;
    live.identify(None, Some("current".into()));
    local.app.adopt(id, live).unwrap();
    local.saves.adopted(&local.app);
    let request = local.app.workspace_mut().load_recent(id, 0).unwrap();
    assert!(matches!(
        local.saves.read(&local.app, &request),
        ReadRoute::Queued
    ));
    let mut loads = Loads::default();
    assert!(matches!(
        next(&mut local, &mut loads).await,
        Route::Provider(_)
    ));
    finish(&mut local, run);
    assert!(matches!(
        reply(
            &mut local,
            &mut loads,
            id,
            Ok(vec![
                HistoricalTurn {
                    native_turn_id: Some("past".into()),
                    ..past("live")
                },
                HistoricalTurn {
                    native_turn_id: Some("current".into()),
                    ..past("rewritten")
                }
            ])
        ),
        Msg::Wake
    ));
    deliver(&mut local, &mut loads, &[]).await;
    close(local).await;
    let mut local = open(dir.path()).await.unwrap();
    let request = local.app.workspace_mut().load_recent(id, 0).unwrap();
    page(&mut local, &mut loads, request, &[]).await;
    let turns = &local.app.sessions()[id.index()].turns;
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].native_turn_id.as_deref(), Some("past"));
    assert_eq!(turns[1].native_turn_id.as_deref(), Some("current"));
    assert_eq!(turns[1].uuid, uuid);
    close(local).await;
}

#[tokio::test]
async fn older_disconnect_across_segments_releases_pending_load_and_sqlite_cursor_stays_local() {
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
        &[("codex", None, "one", Some("native"))],
    )
    .await;
    let run = start(&mut local, id, "claude", "two").run();
    finish(&mut local, run);
    let action = local.app.workspace_mut().load_older(id).unwrap();
    assert!(matches!(
        local.saves.read(&local.app, &action),
        ReadRoute::Queued
    ));
    assert!(
        matches!(next(&mut local,&mut loads).await,Route::Provider(Action::LoadHistory{cursor:Some(c),..}) if c=="native")
    );
    let Route::Message(msg) = loads.provider(
        &mut local.app,
        &local.saves,
        Msg::Disconnected("codex".into(), "offline".into()),
    ) else {
        panic!()
    };
    local.app.update(msg);
    assert!(loads.pending.is_empty());
    let s = &local.app.sessions()[id.index()];
    assert!(!s.pagination.loading_older && s.pagination.older_failed);
    local.app.update(Msg::StorageFailed);
    let request = local.app.workspace_mut().load_older(id).unwrap();
    let ReadRoute::Failed(failure) = local.saves.read(&local.app, &request) else {
        panic!("a SQLite cursor cannot be resumed by a provider")
    };
    assert!(failure.failed.is_some());
    local.app.update(Msg::Stored(*failure));
    let s = &local.app.sessions()[id.index()];
    assert!(s.pagination.older_failed && !s.pagination.loading_older && s.has_older());
    assert_eq!(s.turns.len(), 2);
    assert!(matches!(request, Action::LoadHistory { cursor: None, .. }));
    close(local).await;
}

#[tokio::test]
async fn a_second_client_only_previews_provider_pages_until_the_running_turn_is_finished() {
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
    close(owner).await;
    let mut owner = open(dir.path()).await.unwrap();
    let live = LiveTurn::joined(RunId::session(id), thread("codex"), "live".into());
    let saved_live = serde_json::to_vec(&live).unwrap();
    let uuid = live.uuid();
    let run = owner.app.adopt(id, live).unwrap();
    owner.saves.adopted(&owner.app);
    assert!(matches!(
        owner.synced.recv().await,
        Some(SyncEvent::Committed(_))
    ));
    let partial = ItemSnapshot {
        id: "item".into(),
        info: ItemInfo::message(ItemStatus::Completed),
        text: Some("partial".into()),
    };
    step(&mut owner, run, Change::Item(partial.clone()));
    let request = owner.app.workspace_mut().load_recent(id, 0).unwrap();
    assert!(matches!(
        owner.saves.read(&owner.app, &request),
        ReadRoute::Queued
    ));
    let mut owner_loads = Loads::default();
    assert!(matches!(
        next(&mut owner, &mut owner_loads).await,
        Route::Provider(_)
    ));
    let snapshot = HistoricalTurn {
        items: vec![partial],
        ..past("live")
    };
    assert!(matches!(
        reply(
            &mut owner,
            &mut owner_loads,
            id,
            Ok(vec![past("middle"), snapshot])
        ),
        Msg::Wake
    ));
    deliver(&mut owner, &mut owner_loads, &[]).await;
    let s = &owner.app.sessions()[id.index()];
    assert_eq!(s.turns.len(), 2);
    assert_eq!(s.active_turn().unwrap().uuid, uuid);
    let session = s.uuid;
    let reservation = naive_store::reserve_turn(dir.path(), session).unwrap();
    close(owner).await;

    let mut reader = open(dir.path()).await.unwrap();
    let mut loads = Loads::default();
    let request = reader.app.workspace_mut().load_recent(id, 2).unwrap();
    page(
        &mut reader,
        &mut loads,
        request,
        &[("codex", None, "middle|live", Some("previous"))],
    )
    .await;
    let s = &reader.app.sessions()[id.index()];
    assert_eq!(s.turns.len(), 2);
    assert_eq!(s.turns[1].prompt, "live");
    let request = reader.app.workspace_mut().load_older(id).unwrap();
    assert!(matches!(
        reader.saves.read(&reader.app, &request),
        ReadRoute::Queued
    ));
    assert!(
        matches!(next(&mut reader,&mut loads).await,Route::Provider(Action::LoadHistory{cursor:Some(token),..}) if token=="previous")
    );
    let failed = reply(&mut reader, &mut loads, id, Err("unavailable".into()));
    reader.app.update(failed);
    assert!(reader.app.sessions()[id.index()].pagination.older_failed);
    let request = reader.app.workspace_mut().load_older(id).unwrap();
    page(
        &mut reader,
        &mut loads,
        request,
        &[("codex", Some("previous"), "old", None)],
    )
    .await;
    assert_eq!(reader.app.sessions()[id.index()].turns[0].prompt, "old");
    close(reader).await;

    let mut db = Store::open(dir.path()).await.unwrap();
    let (stored, pending) = db.history(session, id, i64::MAX, 0).await.unwrap();
    assert!(stored.turns.is_empty());
    assert_eq!(pending.unwrap().next, 0);
    drop(db);
    drop(reservation);

    let mut owner = open(dir.path()).await.unwrap();
    let live: LiveTurn = serde_json::from_slice(&saved_live).unwrap();
    let run = owner.app.adopt(id, live).unwrap();
    owner.saves.adopted(&owner.app);
    assert!(matches!(
        owner.synced.recv().await,
        Some(SyncEvent::Committed(_))
    ));
    finish(&mut owner, run);
    close(owner).await;

    let mut reader = open(dir.path()).await.unwrap();
    let request = reader.app.workspace_mut().load_recent(id, 0).unwrap();
    page(
        &mut reader,
        &mut loads,
        request,
        &[("codex", None, "old|middle|live", None)],
    )
    .await;
    close(reader).await;

    let mut db = Store::open(dir.path()).await.unwrap();
    let (stored, pending) = db.history(session, id, i64::MAX, 0).await.unwrap();
    assert!(pending.is_none());
    assert_eq!(stored.turns.len(), 3);
    assert_eq!(stored.turns[2].uuid, uuid);
}

#[tokio::test]
async fn ambiguous_history_stays_readable_without_advancing_backfill() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    let (id, _) = local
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
    let uuid = local.app.sessions()[id.index()].uuid;
    local.saves.queue(&local.app);
    close(local).await;
    let mut local = open(dir.path()).await.unwrap();
    let live = LiveTurn::joined(RunId::session(id), thread("codex"), "go".into());
    let run = local.app.adopt(id, live).unwrap();
    local.saves.adopted(&local.app);
    finish(&mut local, run);
    close(local).await;

    let mut local = open(dir.path()).await.unwrap();
    let mut loads = Loads::default();
    let request = local.app.workspace_mut().load_recent(id, 1).unwrap();
    page(&mut local, &mut loads, request, &[]).await;
    let request = local.app.workspace_mut().load_older_page(id, 2).unwrap();
    page(
        &mut local,
        &mut loads,
        request,
        &[("codex", None, "go|mid|go", Some("before"))],
    )
    .await;
    let s = &local.app.sessions()[id.index()];
    assert!(!s.pagination.older_failed);
    assert_eq!(
        s.turns
            .iter()
            .map(|t| t.prompt.as_str())
            .collect::<Vec<_>>(),
        ["go", "mid", "go"]
    );
    assert!(s.has_older());
    let request = local.app.workspace_mut().load_older(id).unwrap();
    page(
        &mut local,
        &mut loads,
        request,
        &[("codex", Some("before"), "first", None)],
    )
    .await;
    let s = &local.app.sessions()[id.index()];
    assert_eq!(s.turns[0].prompt, "first");
    assert!(!s.has_older());
    close(local).await;
    let mut store = Store::open(dir.path()).await.unwrap();
    let (page, cursor) = store.history(uuid, id, i64::MAX, 0).await.unwrap();
    assert_eq!(page.turns.len(), 1);
    assert_eq!(cursor.unwrap().next, 0);
    let (raw, b) = store.backfill_state(uuid).await.unwrap().unwrap();
    let work = imports::Work::Align(
        (uuid, raw, b),
        Some(thread("codex")),
        (vec![past("go"), past("mid"), past("go")], None),
    );
    assert!(matches!(
        work.run(&mut store).await,
        imports::Event::Saved(Err(_))
    ));
}

#[tokio::test]
async fn overlap_never_jumps_over_an_unrelated_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    local.app.open("/work".into());
    let id = local.app.current().unwrap().id;
    let uuid = local.app.current().unwrap().uuid;
    for prompt in ["same", "recent"] {
        let run = start(&mut local, id, "codex", prompt).run();
        finish(&mut local, run);
    }
    close(local).await;
    let mut db = Store::open(dir.path()).await.unwrap();
    let mut history = vec![past("same"), past("unrelated"), past("recent")];
    db.trim_native(uuid, Some(&thread("codex")), &mut history)
        .await
        .unwrap();
    assert_eq!(history, vec![past("same"), past("unrelated")]);
}

#[tokio::test]
async fn unmatched_tail_turn_still_trims_earlier_overlapping_turns() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    let (id, _) = local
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
    local.saves.queue(&local.app);
    close(local).await;

    let mut local = open(dir.path()).await.unwrap();
    let live = LiveTurn::joined(RunId::session(id), thread("codex"), "live".into());
    let run = local.app.adopt(id, live).unwrap();
    local.saves.adopted(&local.app);
    assert!(matches!(
        local.synced.recv().await,
        Some(SyncEvent::Committed(_))
    ));
    let mut loads = Loads::default();
    let request = local.app.workspace_mut().load_recent(id, 0).unwrap();
    page(
        &mut local,
        &mut loads,
        request,
        &[("codex", None, "old|live", None)],
    )
    .await;
    finish(&mut local, run);
    for prompt in ["second", "third"] {
        let run = start(&mut local, id, "codex", prompt).run();
        finish(&mut local, run);
    }
    close(local).await;

    let mut reopened = open(dir.path()).await.unwrap();
    let request = reopened.app.workspace_mut().load_recent(id, 0).unwrap();
    page(
        &mut reopened,
        &mut loads,
        request,
        &[("codex", None, "old|live|second", None)],
    )
    .await;
    let prompts: Vec<_> = reopened.app.sessions()[id.index()]
        .turns
        .iter()
        .map(|t| t.prompt.as_str())
        .collect();
    assert_eq!(prompts, ["old", "live", "second", "third"]);
    close(reopened).await;
}

/// A prompt from a plugin that a different agent accepted after a handoff.
async fn report(dir: &std::path::Path) -> (LocalWorkspace, SessionId, Origin, LiveTurn) {
    let mut local = open(dir).await.unwrap();
    local.app.open("/work".into());
    let id = local.app.current().unwrap().id;
    let origin = Origin(serde_json::json!({"kind":"report"}));
    local
        .app
        .workspace_mut()
        .set_backend(id, "codex".into(), false);
    let Effect::Agent(Action::Submit(mut submission)) =
        local
            .app
            .submit_shared(id, "Finished".into(), Some(origin.clone()))
    else {
        panic!()
    };
    submission.attach_context("Earlier notes");
    assert!(submission.text.starts_with("<naive-context "));
    assert!(!submission.text.contains("<naive-origin"));
    local.app.workspace_mut().record_handoff(&submission);
    let mut live = LiveTurn::submitted("codex".into(), &submission);
    let change = Change::Started(thread("codex"));
    live.apply(change.clone());
    step(&mut local, submission.run, change);
    (local, id, origin, live)
}

#[tokio::test]
async fn a_plugin_prompt_survives_a_restart_without_frames_in_its_text() {
    let dir = tempfile::tempdir().unwrap();
    let (local, id, origin, live) = report(dir.path()).await;
    let uuid = local.app.current().unwrap().uuid;
    close(local).await;

    let mut wire = serde_json::to_value(&live).unwrap();
    let started_at = wire["turn"]["started_at"].as_i64().unwrap();
    wire["turn"]["started_at"] = (started_at - 154_000).into();
    let live = serde_json::from_value(wire).unwrap();
    let mut local = open(dir.path()).await.unwrap();
    let run = local.app.adopt(id, live).unwrap();
    local.saves.adopted(&local.app);
    local.app.update(Msg::BackendCapabilities(
        "codex".into(),
        naive_client::Capabilities {
            history: true,
            interrupt: true,
            steer: true,
            respond: true,
        },
    ));
    let Effect::Agent(Action::Steer {
        text, origin: sent, ..
    }) = local
        .app
        .steer(id, "Also this".into(), Some(origin.clone()))
    else {
        panic!()
    };
    assert_eq!((text.as_str(), &sent), ("Also this", &Some(origin.clone())));
    local
        .app
        .update(Msg::Agent(AgentEvent::turn(run, Change::Steered(Ok(())))));
    finish(&mut local, run);
    close(local).await;

    let mut db = Store::open(dir.path()).await.unwrap();
    let (page, _) = db.history(uuid, id, i64::MAX, 0).await.unwrap();
    let [turn] = page.turns.as_slice() else {
        panic!()
    };
    assert_eq!(turn.prompt, "Finished");
    assert_eq!(turn.origin, Some(origin.clone()));
    assert_eq!(turn.handoff_context.as_deref(), Some("Earlier notes"));
    assert!((154_000..200_000).contains(&turn.duration_ms.unwrap()));
    assert_eq!(turn.items[0].text, "Also this");
    assert_eq!(turn.items[0].info.data["origin"], origin.0);

    let framed = |kind: &str| Origin(serde_json::json!({ "kind": kind })).attach("Finished");
    for (copy, left) in [
        ("Finished".to_owned(), 1),
        (framed("report"), 1),
        (framed("other"), 2),
    ] {
        let mut history = vec![past("older"), past(&copy)];
        db.trim_native(uuid, Some(&thread("codex")), &mut history)
            .await
            .unwrap();
        assert_eq!(history.len(), left, "{copy}");
    }
}

#[tokio::test]
async fn an_orphan_with_an_origin_recovers_from_a_clean_provider_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let (local, id, origin, _) = report(dir.path()).await;
    let uuid = local.app.current().unwrap().uuid;
    close(local).await;
    let mut db = Store::open(dir.path()).await.unwrap();
    db.load().await.unwrap();
    let orphan = db.orphan(uuid, id).await.unwrap().unwrap();
    assert_eq!(orphan.turn.origin, Some(origin.clone()));
    let mut source = past("Finished");
    source.duration_ms = Some(52);
    let change = orphan.reconcile(uuid, vec![past("older"), source]);
    db.recover(change).await.unwrap().unwrap();
    let (page, _) = db.history(uuid, id, i64::MAX, 0).await.unwrap();
    let turn = &page.turns[0];
    assert_eq!(turn.status, Status::Finished(Outcome::Completed));
    assert_eq!(turn.duration_ms, Some(52));
    assert_eq!(
        (&turn.prompt[..], &turn.origin),
        ("Finished", &Some(origin))
    );
    assert_eq!(turn.handoff_context.as_deref(), Some("Earlier notes"));
}

/// Store earlier turns, lose the last one and recover it from a provider page.
async fn recover(
    earlier: &[(&str, Outcome)],
    origins: [Option<&str>; 2],
    page: &[(&str, &str)],
) -> (usize, Status, Vec<String>) {
    let origin = |kind: Option<&str>| kind.map(|k| Origin(serde_json::json!({ "kind": k })));
    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    local.app.open("/work".into());
    let (id, uuid) = local.app.current().map(|s| (s.id, s.uuid)).unwrap();
    local
        .app
        .workspace_mut()
        .set_backend(id, "opencode".into(), false);
    let turns = earlier
        .iter()
        .map(|(prompt, outcome)| (*prompt, origins[0], Some(outcome)))
        .chain([("Continue", origins[1], None)]);
    for (prompt, kind, outcome) in turns {
        let Effect::Agent(Action::Submit(submission)) =
            local.app.submit_shared(id, prompt.into(), origin(kind))
        else {
            panic!()
        };
        let run = submission.run;
        step(&mut local, run, Change::Started(thread("opencode")));
        if let Some(outcome) = outcome {
            if *outcome == Outcome::Interrupted {
                let change = Change::Delta {
                    item: "answer".into(),
                    text: "old".into(),
                };
                step(&mut local, run, change);
            }
            step(&mut local, run, Change::Finished(outcome.clone()));
        }
    }
    close(local).await;
    let mut db = Store::open(dir.path()).await.unwrap();
    db.load().await.unwrap();
    let orphan = db.orphan(uuid, id).await.unwrap().unwrap();
    let limit = orphan.limit();
    let history = page
        .iter()
        .map(|(prompt, answer)| {
            let mut turn = past(prompt);
            turn.items.push(ItemSnapshot {
                id: "answer".into(),
                info: ItemInfo::message(ItemStatus::Completed),
                text: Some((*answer).into()),
            });
            turn
        })
        .collect();
    db.recover(orphan.reconcile(uuid, history))
        .await
        .unwrap()
        .unwrap();
    let (page, _) = db.history(uuid, id, i64::MAX, 0).await.unwrap();
    let turn = page.turns.last().unwrap();
    assert_eq!(turn.origin, origin(origins[1]));
    let answers = turn.items.iter().map(|i| i.text.clone()).collect();
    (limit, turn.status.clone(), answers)
}

#[tokio::test]
async fn an_orphan_never_takes_the_answer_of_an_earlier_copy_of_its_prompt() {
    let done = Outcome::Completed;
    let lost = (Status::Finished(Outcome::Interrupted), vec![]);
    let found = (Status::Finished(done.clone()), vec!["new".to_owned()]);
    for origins in [[None, Some("wait")], [Some("report"), Some("wait")]] {
        let copies = [("Start", done.clone()), ("Continue", done.clone())];
        for (page, expected) in [
            (vec![("Start", "s"), ("Continue", "old")], &lost),
            (vec![("Continue", "old"), ("Continue", "new")], &found),
            (
                vec![("Continue", "older"), ("Start", "s"), ("Continue", "old")],
                &lost,
            ),
            (vec![("Continue", "old")], &lost),
            (vec![], &lost),
        ] {
            let (limit, status, answers) = recover(&copies, origins, &page).await;
            assert_eq!(limit, 2);
            assert_eq!(&(status, answers), expected, "{origins:?} {page:?}");
        }
    }

    let unseen = [
        ("Start", done.clone()),
        ("Continue", done.clone()),
        ("Other", Outcome::Failed("offline".into())),
    ];
    for (page, expected) in [
        (
            vec![("Continue", "older"), ("Start", "s"), ("Continue", "old")],
            &lost,
        ),
        (
            vec![("Start", "s"), ("Continue", "old"), ("Continue", "new")],
            &found,
        ),
        (
            vec![("Continue", "old"), ("Other", "o"), ("Continue", "new")],
            &found,
        ),
    ] {
        let (limit, status, answers) = recover(&unseen, [None, Some("wait")], &page).await;
        assert_eq!(limit, 3);
        assert_eq!(&(status, answers), expected, "{page:?}");
    }

    let retry = [
        ("Start", done.clone()),
        ("Continue", Outcome::Failed("offline".into())),
    ];
    let (limit, status, answers) = recover(
        &retry,
        [None, Some("wait")],
        &[("Start", "s"), ("Continue", "new")],
    )
    .await;
    assert_eq!(limit, 2);
    assert_eq!(&(status, answers), &found);

    let partial = [("Start", done.clone()), ("Continue", Outcome::Interrupted)];
    for (page, expected) in [
        (vec![("Start", "s"), ("Continue", "old")], &lost),
        (vec![("Continue", "old"), ("Continue", "new")], &found),
    ] {
        let (_, status, answers) = recover(&partial, [None, Some("wait")], &page).await;
        assert_eq!(&(status, answers), expected, "{page:?}");
    }

    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    local.app.open("/work".into());
    let id = local.app.current().unwrap().id;
    let uuid = local.app.current().unwrap().uuid;
    for (prompt, outcome) in [
        ("Start", Some(done.clone())),
        ("Continue", Some(Outcome::Failed("old failure".into()))),
        ("Continue", None),
    ] {
        let run = local
            .app
            .workspace_mut()
            .follow_up(id, prompt.into(), None)
            .unwrap()
            .run;
        step(&mut local, run, Change::Started(thread("opencode")));
        if let Some(outcome) = outcome {
            step(&mut local, run, Change::Finished(outcome));
        }
    }
    close(local).await;
    let mut db = Store::open(dir.path()).await.unwrap();
    db.load().await.unwrap();
    let orphan = db.orphan(uuid, id).await.unwrap().unwrap();
    let failed = HistoricalTurn {
        outcome: Outcome::Failed("old failure".into()),
        ..past("Continue")
    };
    db.recover(orphan.reconcile(uuid, vec![past("Start"), failed]))
        .await
        .unwrap()
        .unwrap();
    let (page, _) = db.history(uuid, id, i64::MAX, 0).await.unwrap();
    assert_eq!(
        page.turns.last().unwrap().status,
        Status::Finished(Outcome::Interrupted)
    );
}

fn readers(dir: &Path) -> Imports {
    std::fs::write(dir.join("provider.lua"),r#"
      return { capabilities = { history = true }, connect = function()
        return { submit = function() end, history = function(id, done, cursor, limit, _, follow)
          assert(not follow and limit > 0)
          if id == "claude-thread" then return done(nil, "Missing JSONL") end
          if cursor then
            assert(cursor == "past")
            return done({{ prompt = "local", items = {}, status = "completed" }})
          end
          done({{ prompt = "external", items = {}, status = "completed", native_turn_id = "ext" }}, nil, "past")
        end }
      end }
    "#).unwrap();
    provider_readers(dir)
}

fn provider_readers(dir: &Path) -> Imports {
    Imports::new(
        ["claude", "codex"]
            .into_iter()
            .map(|name| {
                serde_json::from_value(serde_json::json!({
                    "name":name,"module":"provider","dirs":[],"path":dir.join("?.lua"),"flags":{}
                }))
                .unwrap()
            })
            .collect(),
    )
}

async fn advance_import(local: &mut LocalWorkspace, imports: &mut Imports) -> imports::Event {
    tokio::time::timeout(Duration::from_secs(5),async{
        loop {
            tokio::select!{
                Some(event)=local.synced.recv()=>if let SyncEvent::Import(event)=event{return *event},
                event=imports.next()=>return event
            }
        }
    }).await.unwrap()
}

async fn sync_external(
    local: &mut LocalWorkspace,
    imports: &mut Imports,
    id: SessionId,
) -> Result<usize, String> {
    imports.sync(&mut local.app, &local.saves, id)?;
    loop {
        let event = advance_import(local, imports).await;
        if let Some(msg) = imports.handle(&mut local.app, &local.saves, &Loads::default(), event) {
            let Msg::HistorySynced(target, ref result) = msg else {
                panic!("unexpected sync result")
            };
            assert_eq!(target, id);
            let result = result.clone();
            local.app.update(msg);
            assert!(imports.tasks_idle());
            return result;
        }
    }
}

#[tokio::test]
async fn sync_uses_claude_history_with_changed_status_and_split_steer() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    local.app.open("/work".into());
    let id = local.app.current().unwrap().id;
    let run = start(&mut local, id, "claude", "first").run();
    step(
        &mut local,
        run,
        Change::Finished(Outcome::Failed("timeout".into())),
    );
    let run = start(&mut local, id, "claude", "second").run();
    let mut info = ItemInfo::message(ItemStatus::Completed);
    info.kind = "prompt".into();
    step(
        &mut local,
        run,
        Change::Item(ItemSnapshot {
            id: "steer".into(),
            info,
            text: Some("also".into()),
        }),
    );
    finish(&mut local, run);
    let path = dir.path().join("claude.jsonl");
    std::fs::write(
        dir.path().join("provider.lua"),
        format!(
            r#"
        local history = require("naive.backends.claude.history")
        return {{ capabilities = {{ history = true }}, connect = function()
          return {{ submit = function() end, history = function(_, done, cursor, limit)
            done(history.read([[{}]], cursor, limit))
          end }}
        end }}
    "#,
            path.display()
        ),
    )
    .unwrap();
    let mut imports = provider_readers(dir.path());
    let mut jsonl = String::new();
    for prompt in ["first", "second", "also", "outside"] {
        jsonl.push_str(&format!(r#"{{"type":"user","uuid":"u{prompt}","message":{{"content":"{prompt}"}}}}
{{"type":"assistant","uuid":"a{prompt}","message":{{"id":"m{prompt}","content":[{{"type":"text","text":"answer"}}]}}}}
"#));
        if prompt == "also" {
            std::fs::write(&path, &jsonl).unwrap();
            assert_eq!(sync_external(&mut local, &mut imports, id).await, Ok(0));
        }
    }
    std::fs::write(&path, &jsonl).unwrap();
    assert_eq!(sync_external(&mut local, &mut imports, id).await, Ok(1));
    assert_eq!(sync_external(&mut local, &mut imports, id).await, Ok(0));
    let s = local.app.current().unwrap();
    assert_eq!(s.turns.len(), 3);
    assert_eq!(s.turns[2].prompt, "outside");
    imports.close().await;
    close(local).await;
}

#[tokio::test]
async fn sync_reads_back_to_the_saved_tail_and_updates_the_open_window() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    let mut imports = readers(dir.path());
    local.app.open("/work".into());
    let id = local.app.current().unwrap().id;
    assert!(
        imports
            .sync(&mut local.app, &local.saves, id)
            .unwrap_err()
            .contains("saved")
    );
    let run = start(&mut local, id, "codex", "local").run();
    assert!(
        imports
            .sync(&mut local.app, &local.saves, id)
            .unwrap_err()
            .contains("busy")
    );
    finish(&mut local, run);
    for n in [1, 0] {
        assert_eq!(sync_external(&mut local, &mut imports, id).await, Ok(n));
        let s = local.app.current().unwrap();
        assert_eq!(s.turns.len(), 2);
        assert_eq!(s.turns[1].prompt, "external");
        assert_eq!(s.activity, 2);
        assert!(!s.busy());
    }
    let uuid = local.app.current().unwrap().uuid;
    close(local).await;
    let reservation = naive_store::reserve_turn(dir.path(), uuid).unwrap();
    let mut other = open(dir.path()).await.unwrap();
    assert!(
        imports
            .sync(&mut other.app, &other.saves, id)
            .unwrap_err()
            .contains("read-only")
    );
    drop(reservation);
    close(other).await;
    imports.close().await;
    let mut local = open(dir.path()).await.unwrap();
    let request = local.app.workspace_mut().load_recent(id, 0).unwrap();
    page(&mut local, &mut Loads::default(), request, &[]).await;
    assert_eq!(local.app.current().unwrap().turns.len(), 2);
    close(local).await;
}

#[tokio::test]
async fn background_reports_failure_and_saves_one_page_per_request() {
    use imports::Event;
    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    for provider in ["claude", "codex"] {
        local
            .app
            .create_shared(
                "/work".into(),
                NewSession {
                    conversation: Some(thread(provider)),
                    ..Default::default()
                },
                None,
            )
            .unwrap();
    }
    local.saves.queue(&local.app);
    close(local).await;
    let mut local = open(dir.path()).await.unwrap();
    let mut imports = readers(dir.path());
    let loads = Loads::default();
    for (index, pages) in [(0, 2), (1, 4), (1, 4)] {
        let id = local.app.sessions()[index].id;
        assert!(
            imports
                .backfill(&local.app, &local.saves, &loads, Some(id))
                .is_none()
        );
        for step in 0..pages {
            let event = advance_import(&mut local, &mut imports).await;
            match (step, &event) {
                (0, Event::Picked(Some((uuid, ..)))) => {
                    assert_eq!(*uuid, local.app.sessions()[index].uuid)
                }
                (1, Event::Read(_, _, Err(e))) if index == 0 => {
                    assert!(e.contains("Missing JSONL"))
                }
                (1, Event::Read(_, _, Ok(_))) if index == 1 => {}
                (2, Event::Aligned(..)) => {}
                (3, Event::Saved(Ok(true))) => {}
                _ => panic!("unexpected background step {step}"),
            }
            let msg = imports.handle(&mut local.app, &local.saves, &loads, event);
            if step == pages - 1 {
                let Some(Msg::Backfilled(result)) = msg else {
                    panic!("missing backfill reply")
                };
                if index == 0 {
                    assert!(result.unwrap_err().contains("Missing JSONL"))
                } else {
                    assert_eq!(result, Ok(true))
                }
                assert!(imports.tasks_idle());
            } else {
                assert!(msg.is_none())
            }
        }
    }
    let s = &local.app.sessions()[1];
    assert!(s.turns.is_empty());
    let id = s.id;
    let request = local.app.workspace_mut().load_recent(id, 0).unwrap();
    assert!(matches!(
        imports.backfill(&local.app, &local.saves, &loads, Some(id)),
        Some(Msg::Backfilled(Ok(false)))
    ));
    page(&mut local, &mut Loads::default(), request, &[]).await;
    let s = &local.app.sessions()[1];
    assert_eq!(s.turns.len(), 2);
    assert!(!s.has_older());
    imports.close().await;
    close(local).await;
}

#[tokio::test]
async fn relations_follow_queued_turns_and_unknown_ones_keep_the_writer_alive() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    let mut live = Vec::new();
    for directory in ["/one", "/two"] {
        local.app.open(directory.into());
        let id = local.app.current().unwrap().id;
        live.push(start(&mut local, id, directory, "go"));
    }
    let [from, to] = [live[0].uuid(), live[1].uuid()];
    let relation = |to| NewRelation {
        from,
        to,
        kind: "plugin.kind".into(),
        data: None,
    };
    let (known, unknown) = (Uuid::now_v7(), Uuid::now_v7());
    local.saves.relate(unknown, relation(Uuid::now_v7()));
    local.saves.relate(known, relation(to));
    let mut replies = Vec::new();
    while replies.len() < 2 {
        if let Some(SyncEvent::Related(token, result)) = local.synced.recv().await {
            replies.push((token, result));
        }
    }
    let (token, saved) = replies.pop().unwrap();
    assert_eq!(token, known);
    let saved = saved.unwrap();
    assert_eq!((saved[0].from_turn, saved[0].to_turn), (from, to));
    assert_eq!(
        replies.pop(),
        Some((unknown, Err("Unknown turn".to_string())))
    );
    let query = naive_client::RelationQuery {
        turns: vec![to],
        ..Default::default()
    };
    assert_eq!(local.search.turn_relations(query).await.unwrap(), saved);
    close(local).await;
}

fn echo(app: &mut App) -> naive_backend::InMemory {
    let lua = mlua::Lua::new();
    lua.load(
        r#"
        package.preload.echo = function()
          return { capabilities = {}, connect = function()
            return { submit = function(run, text, _, native_id)
              assert((text == "one" and native_id == nil) or native_id == "echo-thread")
              run:started(native_id or "echo-thread")
              if text ~= "running" then
                run:final("reply", "Echo " .. text)
                run:finish("completed")
              end
            end }
          end }
        end
    "#,
    )
    .exec()
    .unwrap();
    let backend = naive_backend::InMemory::new(lua, "echo".into(), "echo".into()).unwrap();
    app.update(Msg::BackendCapabilities(
        "echo".into(),
        backend.capabilities(),
    ));
    backend
}

fn submit_echo(
    local: &mut LocalWorkspace,
    backend: &mut naive_backend::InMemory,
    id: SessionId,
    text: &str,
) {
    let Effect::Agent(action @ Action::Submit(_)) = local.app.submit_shared(id, text.into(), None)
    else {
        panic!("submit blocked")
    };
    for event in backend.command("echo", action).unwrap() {
        let msg = Msg::Agent(event);
        let runs = boundaries(&local.app, &msg);
        local.app.update(msg);
        if !runs.is_empty() {
            local.saves.record(&local.app, runs);
        }
    }
}

#[tokio::test]
async fn submit_only_backend_reopens_and_interrupts_without_native_reads() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    local.app.open("/work".into());
    let id = local.app.current().unwrap().id;
    local
        .app
        .workspace_mut()
        .set_backend(id, "echo".into(), false);
    let mut backend = echo(&mut local.app);
    submit_echo(&mut local, &mut backend, id, "one");
    submit_echo(&mut local, &mut backend, id, "two");
    close(local).await;

    let mut local = open(dir.path()).await.unwrap();
    let mut backend = echo(&mut local.app);
    let request = local.app.workspace_mut().load_recent(id, 0).unwrap();
    page(&mut local, &mut Loads::default(), request, &[]).await;
    let s = local.app.workspace().get(id).unwrap();
    assert_eq!(s.turns.len(), 2);
    assert_eq!(s.turns[1].items[0].text, "Echo two");
    submit_echo(&mut local, &mut backend, id, "three");
    submit_echo(&mut local, &mut backend, id, "running");
    close(local).await;

    let mut local = open(dir.path()).await.unwrap();
    let _backend = echo(&mut local.app);
    let request = local.app.workspace_mut().load_recent(id, 0).unwrap();
    page(&mut local, &mut Loads::default(), request, &[]).await;
    let s = local.app.workspace().get(id).unwrap();
    assert_eq!(s.pagination.history, History::Ready);
    assert_eq!(s.turns.len(), 4);
    assert_eq!(s.turns[2].items[0].text, "Echo three");
    assert_eq!(s.turns[3].status, Status::Finished(Outcome::Interrupted));
    assert_eq!(
        sync_external(&mut local, &mut Imports::new(vec![]), id)
            .await
            .unwrap_err(),
        "echo does not support history"
    );
    assert!(matches!(local.app.focus_live(id), Effect::None));
    assert_eq!(local.app.notice(), Some("echo does not support history"));
    assert_eq!(local.app.workspace().get(id).unwrap().turns.len(), 4);
    close(local).await;
}

#[tokio::test]
async fn backfill_skips_missing_readers_without_consuming_the_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = open(dir.path()).await.unwrap();
    for provider in ["claude", "codex", "removed"] {
        local
            .app
            .create_shared(
                "/work".into(),
                NewSession {
                    conversation: Some(thread(provider)),
                    ..Default::default()
                },
                None,
            )
            .unwrap();
    }
    local.saves.queue(&local.app);
    close(local).await;
    let mut local = open(dir.path()).await.unwrap();
    let id = local.app.sessions()[0].id;
    let uuid = local.app.sessions()[0].uuid;
    let other = local.app.sessions()[1].uuid;
    std::fs::write(
        dir.path().join("provider.lua"),
        r#"
        return { capabilities = { history = false }, connect = function()
            return { submit = function() end }
        end }
    "#,
    )
    .unwrap();
    let mut imports = provider_readers(dir.path());
    let loads = Loads::default();
    assert!(
        imports
            .backfill(&local.app, &local.saves, &loads, Some(id))
            .is_none()
    );
    let picked = advance_import(&mut local, &mut imports).await;
    assert!(
        imports
            .handle(&mut local.app, &local.saves, &loads, picked)
            .is_none()
    );
    let read = advance_import(&mut local, &mut imports).await;
    assert!(matches!(
        imports.handle(&mut local.app, &local.saves, &loads, read),
        Some(Msg::Backfilled(Ok(false)))
    ));
    assert!(
        imports
            .backfill(&local.app, &local.saves, &loads, None)
            .is_none()
    );
    let listed = advance_import(&mut local, &mut imports).await;
    let Some(Msg::Incomplete(Ok(rows))) =
        imports.handle(&mut local.app, &local.saves, &loads, listed)
    else {
        panic!()
    };
    assert_eq!(rows, vec![(other, "codex".into())]);
    imports.close().await;
    close(local).await;
    let mut db = Store::open(dir.path()).await.unwrap();
    assert!(db.backfill_state(uuid).await.unwrap().is_some());
}

#[test]
fn submit_only_backend_without_storage_settles_the_history_request() {
    let mut app = App::default();
    let mut backend = echo(&mut app);
    let (id, Effect::Agent(action)) = app
        .create_shared(
            "/work".into(),
            NewSession {
                backend: Some("echo".into()),
                conversation: Some(thread("echo")),
                ..Default::default()
            },
            None,
        )
        .unwrap()
    else {
        panic!()
    };
    for event in backend.command("echo", action).unwrap() {
        app.update(Msg::Agent(event));
    }
    assert_eq!(
        app.workspace().get(id).unwrap().pagination.history,
        History::Failed("Backend does not support history".into())
    );
}

#[tokio::test]
async fn unsupported_legacy_head_allows_submit_and_keeps_the_import_cursor() {
    for switched in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut initial = App::default();
        let id = initial.workspace_mut().restore(
            "/work".into(),
            naive_core::Record {
                meta: naive_core::SessionMeta {
                    conversation: Some(thread("echo")),
                    ..Default::default()
                },
                previous_conversations: if switched {
                    vec![naive_client::Segment {
                        conversation: thread("codex"),
                        end: 1,
                    }]
                } else {
                    vec![]
                },
                activity: if switched { 2 } else { 1 },
                ..naive_core::Record::new()
            },
        );
        let uuid = initial.sessions()[id.index()].uuid;
        let mut db = Store::open(dir.path()).await.unwrap();
        db.save(&SavedState::default(), &initial.saved_state())
            .await
            .unwrap();
        let (cursor, _) = db.backfill_state(uuid).await.unwrap().unwrap();
        drop(db);

        let mut local = open(dir.path()).await.unwrap();
        let mut loads = Loads::default();
        let mut backend = (!switched).then(|| echo(&mut local.app));
        let Effect::Agent(action) = local.app.dispatch(Command::Focus(id)) else {
            panic!()
        };
        assert!(matches!(
            local.saves.read(&local.app, &action),
            ReadRoute::Queued
        ));
        let route = match next(&mut local, &mut loads).await {
            Route::Provider(action) if switched => {
                let mut reader = echo(&mut local.app);
                let event = reader.command("echo", action).unwrap().pop().unwrap();
                backend = Some(reader);
                loads.provider(&mut local.app, &local.saves, Msg::Agent(event))
            }
            other => other,
        };
        let Route::Message(msg) = route else { panic!() };
        local.app.update(msg);
        let s = local.app.workspace().get(id).unwrap();
        assert_eq!(s.pagination.history, History::Ready);
        assert!(s.pagination.older_failed && s.has_older() && s.turns.is_empty());
        assert!(
            local
                .app
                .notice()
                .unwrap()
                .contains("does not support history")
        );
        let backend = backend.as_mut().unwrap();
        submit_echo(&mut local, backend, id, "continue");
        submit_echo(&mut local, backend, id, "more");
        let action = local.app.workspace_mut().load_older(id).unwrap();
        assert!(matches!(
            local.saves.read(&local.app, &action),
            ReadRoute::Queued
        ));
        let Route::Message(msg) = next(&mut local, &mut loads).await else {
            panic!()
        };
        local.app.update(msg);
        let s = local.app.workspace().get(id).unwrap();
        assert_eq!(
            s.turns
                .iter()
                .map(|t| t.prompt.as_str())
                .collect::<Vec<_>>(),
            ["continue", "more"]
        );
        assert!(s.pagination.older_failed && s.has_older());
        close(local).await;
        let mut db = Store::open(dir.path()).await.unwrap();
        assert_eq!(db.backfill_state(uuid).await.unwrap().unwrap().0, cursor);
        let (saved, _) = db.history(uuid, id, i64::MAX, 2).await.unwrap();
        assert_eq!(saved.turns[1].prompt, "more");
        assert_eq!(saved.turns[0].prompt, "continue");
        assert_eq!(saved.turns[0].items[0].text, "Echo continue");
        drop(db);
        if !switched {
            let mut local = open(dir.path()).await.unwrap();
            let mut capabilities = backend.capabilities();
            capabilities.history = true;
            local
                .app
                .update(Msg::BackendCapabilities("echo".into(), capabilities));
            let action = local.app.workspace_mut().load_recent(id, 2).unwrap();
            page(&mut local, &mut loads, action, &[]).await;
            let action = local.app.workspace_mut().load_older(id).unwrap();
            page(
                &mut local,
                &mut loads,
                action,
                &[("echo", None, "old|continue|more", None)],
            )
            .await;
            let s = local.app.workspace().get(id).unwrap();
            assert_eq!(
                s.turns
                    .iter()
                    .map(|t| t.prompt.as_str())
                    .collect::<Vec<_>>(),
                ["old", "continue", "more"]
            );
            assert!(!s.has_older());
            close(local).await;
        }
    }
}
