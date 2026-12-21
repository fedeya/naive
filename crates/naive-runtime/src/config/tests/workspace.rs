use super::*;
use naive_client::{Action, AgentEvent, Change, ItemId};
use naive_ui::{Bounds, Workspace};

#[test]
fn board_uses_three_lanes_and_can_restore_the_default_layout_at_runtime() {
    let mut config = parse(include_str!("../../../../../examples/board.lua")).unwrap();
    let mut app = App::default();
    app.open("/a".into());
    app.open("/b".into());
    let runtime = &mut config.runtime;
    let panes = runtime.compose(&mut app, 120, 22);
    assert_eq!(panes.len(), 5);
    assert_eq!(
        panes[2].bounds,
        Bounds {
            x: 80,
            y: 0,
            width: 40,
            height: 9
        }
    );
    assert_eq!(
        panes[3].bounds,
        Bounds {
            x: 0,
            y: 9,
            width: 120,
            height: 10
        }
    );
    assert_eq!(panes[2].list.as_ref().unwrap().rows.len(), 2);
    let old = panes[2].id;
    let id = app.current().unwrap().id;
    run(
        runtime,
        &mut app,
        Command::SetDraft {
            session: id,
            text: "Test".into(),
        },
    );
    assert!(matches!(
        run(runtime, &mut app, Command::Submit),
        Effect::Agent(Action::Submit(_))
    ));
    let panes = runtime.compose(&mut app, 120, 22);
    assert_eq!(
        panes[1].list.as_ref().unwrap().rows[0].key,
        ItemId::Integer(2)
    );
    assert_eq!(panes[2].list.as_ref().unwrap().rows.len(), 1);
    run(runtime, &mut app, leader_callback(&config.keymap, 'b'));
    let panes = runtime.compose(&mut app, 120, 22);
    assert_eq!(panes.len(), 3);
    assert_eq!(
        panes[0].bounds,
        Bounds {
            x: 0,
            y: 0,
            width: 29,
            height: 22
        }
    );
    assert!(app.panels.get(old).is_none());
    run(
        runtime,
        &mut app,
        Command::Activate(old, Some(ItemId::Integer(1))),
    );
    assert_eq!(app.current().unwrap().id, id);
}

#[test]
fn two_lists_keep_independent_cursors_and_activate_original_values() {
    let mut runtime = parse(
        r#"
        local ui = naive.ui
        ui.sidebar = function(ctx)
          local function list(key)
            return ui.list {
              key = key,
              items = { { id = 1, title = "same" }, { id = "1", title = "same" } },
              render = function(item) return item.title end,
              on_activate = function(item) naive.notify(key .. " " .. type(item.id)) end,
            }
          end
          return ui.column { list("one"), list("two") }
        end
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.open("/a".into());
    let panes = runtime.compose(&mut app, 100, 16);
    let (one, two) = (panes[0].id, panes[1].id);
    let key = ItemId::Text("1".into());
    run(
        &mut runtime,
        &mut app,
        Command::SelectItem(one, key.clone()),
    );
    runtime.compose(&mut app, 100, 16);
    assert_eq!(
        app.panels
            .get(one)
            .unwrap()
            .list
            .as_ref()
            .unwrap()
            .cursor
            .as_ref(),
        Some(&key)
    );
    assert_eq!(
        app.panels.get(two).unwrap().list.as_ref().unwrap().cursor,
        Some(ItemId::Integer(1))
    );
    run(&mut runtime, &mut app, Command::Activate(one, Some(key)));
    assert_eq!(app.notice(), Some("one string"));
}

#[test]
fn only_visible_rows_render_and_agent_text_reuses_the_snapshot() {
    let mut runtime = parse(
        r#"
        local sidebar = naive.ui.sidebar
        builds, renders = 0, 0
        naive.ui.sidebar = function(ctx)
          builds = builds + 1
          local view = sidebar(ctx)
          local render = view.render
          view.render = function(...)
            renders = renders + 1
            return render(...)
          end
          return view
        end
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    for index in 0..40 {
        app.open(format!("/p{index}").into());
    }
    let session = app.current().unwrap().id;
    run(
        &mut runtime,
        &mut app,
        Command::SetDraft {
            session,
            text: "hello".into(),
        },
    );
    let Effect::Agent(Action::Submit(submission)) = run(&mut runtime, &mut app, Command::Submit)
    else {
        panic!("expected submission")
    };
    runtime.compose(&mut app, 100, 12);
    for _ in 0..50 {
        let update = runtime.update(
            &mut app,
            Msg::Agent(AgentEvent::Turn {
                run: submission.run,
                change: Change::Delta {
                    item: "a".into(),
                    text: "x".into(),
                },
            }),
        );
        assert!(update.redraw);
        runtime.compose(&mut app, 100, 12);
    }
    assert_eq!(runtime.lua.globals().get::<usize>("builds").unwrap(), 1);
    assert_eq!(runtime.lua.globals().get::<usize>("renders").unwrap(), 5);
    runtime.compose(&mut app, 100, 14);
    assert_eq!(runtime.lua.globals().get::<usize>("renders").unwrap(), 11);
}

#[test]
fn broken_views_leave_usable_native_surfaces_and_can_recover() {
    for broken in [
        "error('bad sidebar')",
        "local view = sidebar(ctx); view.items[2] = view.items[1]; return view",
        "local view = sidebar(ctx); view.render = function() error('bad row') end; return view",
        "local view = naive.ui.column {}; view[1] = view; return view",
    ] {
        let mut config = parse(&format!(
            r#"
            local sidebar = naive.ui.sidebar
            naive.ui.sidebar = function(ctx) {broken} end
            naive.keymap.set("n", "<leader>b", function() naive.ui.sidebar = sidebar end)
        "#
        ))
        .unwrap();
        let runtime = &mut config.runtime;
        let mut app = App::default();
        app.open("/project".into());
        let panes = runtime.compose(&mut app, 100, 12);
        assert_eq!(panes.len(), 2);
        assert_eq!(panes[0].id, app.panels.transcript());
        assert_eq!(panes[1].id, app.panels.prompt());
        assert!(app.notice().unwrap().contains("Lua"));
        let prompt = app.panels.prompt();
        run(runtime, &mut app, Command::FocusPanel(prompt));
        assert_eq!(runtime.compose(&mut app, 100, 12).len(), 2);
        run(runtime, &mut app, leader_callback(&config.keymap, 'b'));
        assert_eq!(runtime.compose(&mut app, 100, 12).len(), 3);
    }
}
