use super::*;

#[test]
fn a_dialog_keeps_its_preload_apart_from_the_workspace() {
    let mut app = App::default();
    app.open("/one".into());
    app.open("/two".into());
    let [below, above] = [0, 1].map(|i| app.sessions()[i].id);
    app.set_prefetch(Some(below));
    dialog(&mut app);
    assert_eq!(app.prefetch_candidate(), None);
    app.set_prefetch(Some(above));
    assert_eq!(app.prefetch_candidate(), Some(above));
    dismiss(&mut app);
    assert_eq!(app.prefetch_candidate(), Some(below));
    app.forget(below);
    assert_eq!(app.prefetch_candidate(), None);
}

#[test]
fn pending_draft_edits_survive_a_focus_change_and_are_consumed_once() {
    let mut app = App::default();
    app.open("/a".into());
    let id = app.current().unwrap().id;
    for text in ["a", "ab", "ab", "abc"] {
        app.edit_draft(id, text.into());
    }
    app.open("/b".into());
    assert!(app.take_draft_edits(app.current().unwrap()).is_empty());
    app.dispatch(Command::Focus(id));
    let current = app.current().unwrap();
    assert_eq!(app.take_draft_edits(current), ["", "a", "ab"]);
    assert!(app.take_draft_edits(current).is_empty());
}

#[test]
fn external_replacement_invalidates_pending_edits_even_if_the_text_returns() {
    let mut app = App::default();
    app.open("/a".into());
    let session = app.current().unwrap().id;
    app.edit_draft(session, "target".into());
    for text in ["other", "target"] {
        app.dispatch(Command::SetDraft {
            session,
            text: text.into(),
        });
    }
    assert!(app.take_draft_edits(app.current().unwrap()).is_empty());
}

#[test]
fn bulk_labels_match_individual_labels_for_shared_suffixes() {
    let mut app = App::default();
    for path in ["/a/pkg/app", "/b/pkg/app", "/c/app", "/app", "/other", "/"] {
        app.open(path.into());
    }
    for path in ["/srv/app", "/other", "/x/other"] {
        app.workspace_mut()
            .restore_on_host(Some("studio".into()), path.into(), Default::default());
    }
    let labels = app.project_labels();
    for s in app.live_sessions() {
        assert_eq!(labels[&(s.host.as_deref(), s.project())], app.label(s));
    }
    assert_eq!(labels[&(Some("studio"), "/srv/app".as_ref())], "app");
    assert_eq!(labels[&(Some("studio"), "/x/other".as_ref())], "x/other");
    assert_eq!(labels[&(None, "/other".as_ref())], "other");
}

#[test]
fn switching_focus_keeps_each_draft_and_reuses_the_original_session() {
    let mut app = App::default();
    for path in ["/a/app", "/b/app"] {
        app.open(path.into());
        app.dispatch(Command::Insert);
        app.dispatch(Command::SetDraft {
            session: app.current().unwrap().id,
            text: format!("draft for {path}"),
        });
        app.dispatch(Command::Normal);
    }
    app.dispatch(Command::Alternate);
    assert_eq!(app.current().unwrap().draft, "draft for /a/app");
    assert_eq!(app.label(app.current().unwrap()), "a/app");
    app.open("/a/app".into());
    assert_eq!(app.sessions().len(), 2);
    app.dispatch(Command::Alternate);
    assert_eq!(app.current().unwrap().draft, "draft for /b/app");
}

#[test]
fn a_draft_update_targets_its_session_even_after_a_switch() {
    let mut app = App::default();
    app.open("/first".into());
    let first = app.current().unwrap().id;
    app.open("/second".into());
    app.dispatch(Command::SetDraft {
        session: first,
        text: "from first".into(),
    });
    assert!(app.current().unwrap().draft.is_empty());
    app.dispatch(Command::Alternate);
    assert_eq!(app.current().unwrap().draft, "from first");
}

#[test]
fn cancelling_the_picker_preserves_navigation_history() {
    let mut app = App::default();
    app.open("/a".into());
    app.open("/b".into());
    dialog(&mut app);
    app.resolve("~/pro/other".into(), OpenIntent::Resume);
    dismiss(&mut app);
    app.dispatch(Command::Alternate);
    assert_eq!(app.current().unwrap().directory, PathBuf::from("/a"));
}
