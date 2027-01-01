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
    let panes = runtime.compose(&mut app, 120, 24);
    assert_eq!(panes.len(), 12);
    assert_eq!(
        panes[6].bounds,
        Bounds {
            x: 80,
            y: 2,
            width: 40,
            height: 8
        }
    );
    assert_eq!(
        panes[7].bounds,
        Bounds {
            x: 0,
            y: 10,
            width: 120,
            height: 9
        }
    );
    assert_eq!(panes[6].document().unwrap().rows.len(), 4);
    let old = panes[6].id;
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
    let panes = runtime.compose(&mut app, 120, 24);
    assert_eq!(&*panes[4].document().unwrap().rows[0].geometry.item, "2");
    assert_eq!(panes[6].document().unwrap().rows.len(), 2);
    run(runtime, &mut app, leader_callback(&config.keymap, 'b'));
    let panes = runtime.compose(&mut app, 120, 24);
    assert_eq!(panes.len(), 11);
    assert!(panes.iter().any(|p| p.document().is_some()));
    let status = panes.iter().find(|p| p.bounds.y == 23).unwrap();
    assert_eq!((status.bounds.width, status.bounds.height), (120, 1));
    assert!(status.text().is_some());
    let bounds = |x, y, width, height| Bounds {
        x,
        y,
        width,
        height,
    };
    assert_eq!(panes[0].bounds, bounds(0, 0, 27, 2));
    assert_eq!(panes[1].bounds, bounds(27, 0, 3, 2));
    assert_eq!(panes[2].bounds, bounds(0, 2, 30, 1));
    assert_eq!(panes[3].bounds, bounds(0, 3, 30, 20));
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
        ui.root(function(ctx)
          local function list(key)
            local rows = {}
            for i,id in ipairs{1,"1"} do
              rows[i]={id=type(id)..id,text={ui.span("same")},on_activate=function()
                assert(ui.document_state("one").cursor.item=="string1")
                assert(ui.document_state("two").cursor.item=="number1")
                assert(ui.document_state("missing")==nil)
                ui.set_cursor("two",second)
                naive.notify(key.." "..type(id))
              end}
            end
            return require("naive.ui.rows").view(ctx.session.conversation,key):document(rows,{key=key})
          end
          return ui.column { list("one"), list("two") }
        end)
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.open("/a".into());
    let panes = runtime.compose(&mut app, 100, 16);
    let (one, two) = (panes[0].id, panes[1].id);
    let document = panes[0].document().unwrap();
    let generation = document.generation;
    let key = document.rows[1].key.clone();
    let rows = &panes[1].document().unwrap().rows;
    let (first, second) = (rows[0].key.clone(), rows[1].key.clone());
    let ItemId::Integer(n) = second else { panic!() };
    runtime.lua.globals().set("second", n).unwrap();
    run(&mut runtime, &mut app, Command::FocusPanel(one));
    run(
        &mut runtime,
        &mut app,
        Command::ListKey(one, "<Down>".into(), Some(generation)),
    );
    runtime.compose(&mut app, 100, 16);
    assert_eq!(
        app.panels
            .get(one)
            .unwrap()
            .list()
            .as_ref()
            .unwrap()
            .cursor
            .as_ref(),
        Some(&key)
    );
    assert_eq!(
        app.panels.get(two).unwrap().list().unwrap().cursor,
        Some(first)
    );
    run(&mut runtime, &mut app, Command::Activate(one, Some(key)));
    assert_eq!(notification(&runtime).as_deref(), Some("one string"));
    assert_eq!(app.panel(), two);
    assert_eq!(
        app.panels.get(two).unwrap().list().unwrap().cursor,
        Some(second)
    );
}

#[test]
fn only_visible_rows_render_and_agent_text_reuses_the_snapshot() {
    let mut runtime = parse(
        r#"
        local sidebar = require("naive.components.sidebar")
        builds, renders = 0, 0
        require("naive.defaults").setup { sidebar = function(ctx)
          builds = builds + 1
          local view = sidebar(ctx)
          local document = view[#view]
          local decorate = document.decorate
          document.decorate = function(...)
            renders = renders + 1
            return decorate(...)
          end
          return view
        end }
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
    runtime.compose(&mut app, 100, 14);
    let builds = runtime.lua.globals().get::<usize>("builds").unwrap();
    assert!((1..=2).contains(&builds));
    let count = |runtime: &Runtime| runtime.lua.globals().get::<usize>("renders").unwrap();
    let revision = |runtime: &Runtime| {
        let revision = "return naive.ui.document_state('sessions').buffer.revision";
        runtime.lua.load(revision).eval::<u64>().unwrap()
    };
    assert_eq!(count(&runtime) % 10, 0);
    let published = revision(&runtime);
    for _ in 0..50 {
        let before = count(&runtime);
        let update = runtime.update(
            &mut app,
            Msg::Agent(AgentEvent::turn(
                submission.run,
                Change::Delta {
                    item: "a".into(),
                    text: "x".into(),
                },
            )),
        );
        assert!(update.redraw);
        runtime.compose(&mut app, 100, 14);
        assert_eq!(count(&runtime) - before, 10);
    }
    assert_eq!(
        runtime.lua.globals().get::<usize>("builds").unwrap(),
        builds
    );
    assert_eq!(revision(&runtime), published);
    let before = count(&runtime);
    runtime.compose(&mut app, 100, 16);
    assert_eq!(count(&runtime) - before, 12);
}

#[test]
fn broken_views_show_the_error_and_can_recover() {
    for broken in [
        "error('bad sidebar')",
        "return naive.ui.input { key = 'bad', padding = 99, on_submit = print }",
        "return naive.ui.input { key = 'bad', footer = function() error('bad footer') end, on_submit = print }",
        "return naive.ui.surface(ctx.surfaces.prompt)",
        "return naive.ui.input { key = 'extra', buffer = ctx.draft, on_submit = print }",
        "return naive.ui.input { key = 'bad', initial = 'x', buffer = ctx.draft, on_submit = print }",
        "return naive.ui.input { key = 'bad', insert_keys = { ['<C-c>'] = print }, on_submit = print }",
        "return naive.ui.column { naive.ui.text('a', { key = 'same' }), naive.ui.text('b', { key = 'same' }) }",
        "local view = sidebar(ctx); view[#view + 1] = view[#view]; return view",
        "local rows = require('naive.session_rows'); local mount = rows.mount; rows.mount = function(ctx, key, list, opts) list[2] = list[1]; return mount(ctx, key, list, opts) end; local view = sidebar(ctx); rows.mount = mount; return view",
        "local view = sidebar(ctx); view[#view].decorate = function() error('bad row') end; return view",
        "local view = naive.ui.column {}; view[1] = view; return view",
    ] {
        let mut config = parse(&format!(
            r#"
            local sidebar = require("naive.components.sidebar")
            require("naive.defaults").setup {{ sidebar = function(ctx) {broken} end }}
            naive.keymap.set("n", "<leader>b", function() require("naive.defaults").setup() end)
        "#
        ))
        .unwrap();
        let runtime = &mut config.runtime;
        let mut app = App::default();
        app.open("/project".into());
        let panes = runtime.compose(&mut app, 100, 12);
        assert_eq!(panes.len(), 1, "{broken}");
        assert_eq!(panes[0].id, app.panel());
        assert!(
            panes[0].text().unwrap().lines[0].spans[0]
                .text
                .contains("Lua")
        );
        assert!(app.notice().unwrap().contains("Lua"));
        assert_eq!(
            app.notice().unwrap().contains("duplicate item ID"),
            broken.contains("list[2] = list[1]")
        );
        app.notify("updated emergency notice".into());
        let refreshed = runtime.compose(&mut app, 100, 12);
        assert_eq!(
            refreshed[0].text().unwrap().lines[0].spans[0].text,
            "updated emergency notice"
        );
        run(runtime, &mut app, leader_callback(&config.keymap, 'b'));
        let recovered = runtime.compose(&mut app, 100, 12);
        assert!(recovered.iter().any(|p| p.input().is_some()));
        assert!(recovered.iter().any(|p| p.document().is_some()));
    }
}

#[test]
fn resizing_a_custom_root_retires_the_field_without_touching_drafts() {
    let mut runtime = parse(
        r#"
        local ui = naive.ui
        ui.root(function(ctx)
          return ui.column {
            ui.stack {
              active = ctx.width >= 80 and 1 or 2,
              ui.input { key = "field", on_submit = function(text) naive.notify(text) end },
              ui.scroll { key = "log", text = "one\ntwo\nthree" },
            }
          }
        end)
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.open("/project".into());
    let before = app.saved_state();
    let input = runtime.compose(&mut app, 100, 12)[0].id;
    run(&mut runtime, &mut app, Command::EditField(input));
    run(
        &mut runtime,
        &mut app,
        Command::SetField(input, "search".into()),
    );
    assert_eq!(app.mode(), Mode::Insert);
    let log = runtime.compose(&mut app, 60, 12)[0].id;
    assert_eq!(app.mode(), Mode::Normal);
    assert_eq!(app.panel(), log);
    assert!(app.panels.get(input).is_none());
    run(
        &mut runtime,
        &mut app,
        Command::Input(input, naive_client::InputAction::Submit),
    );
    assert!(app.notice().is_none());
    run(
        &mut runtime,
        &mut app,
        Command::ScrollPanel {
            panel: log,
            step: 1,
            height: 2,
        },
    );
    assert_eq!(app.panels.get(log).unwrap().offset, 1);
    assert_eq!(before, app.saved_state());
}

#[test]
fn conceal_remeasures_a_modal_input_when_the_cursor_enters_a_range() {
    use naive_ui::DraftCursor;
    let mut runtime = parse(
        r#"
        require("naive.defaults").setup { composer = function(ctx)
          return naive.ui.input {
            key = "draft", buffer = ctx.draft, vim = true, max_rows = 5,
            conceal = function(text)
              return { { start = 0, finish = #text - 1, text = "🍊" } }
            end,
            on_submit = print,
          }
        end }
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.open("/project".into());
    let session = app.current().unwrap().id;
    let text = "x".repeat(60);
    run(
        &mut runtime,
        &mut app,
        Command::SetDraft {
            session,
            text: text.clone(),
        },
    );
    for (width, input_width, expanded_rows) in [(40, 24, 3), (71, 40, 2)] {
        let mut height = |cursor| {
            let panes = runtime.compose_with_titles(
                &mut app,
                width,
                20,
                cursor,
                naive_ui::EffectiveMode::Normal,
                &mut |_| None,
            );
            let pane = panes.iter().find(|pane| pane.input().is_some()).unwrap();
            assert_eq!(pane.bounds.width, input_width);
            pane.bounds.height
        };
        assert_eq!(height(DraftCursor::At(60)), 1);
        assert_eq!(height(DraftCursor::At(20)), expanded_rows);
        assert_eq!(height(DraftCursor::At(59)), 1);
        assert_eq!(height(DraftCursor::Selecting(59)), expanded_rows);
    }
    assert_eq!(app.current().unwrap().draft, text);
}

#[test]
fn bundled_composer_uses_the_session_buffer_and_preserves_later_edits() {
    let mut runtime = parse("").unwrap().runtime;
    let mut app = App::default();
    let open = app.resolve(
        "/project".into(),
        naive_client::OpenIntent::Create(Default::default()),
    );
    let Effect::Open(token, _) = open else {
        panic!()
    };
    runtime.update(&mut app, Msg::Resolved(token, Ok("/project".into())));
    let session = app.current().unwrap().id;
    let panes = runtime.compose(&mut app, 100, 16);
    let prompt = app.panels.prompt();
    assert!(app.panels.get(prompt).unwrap().input().is_some());
    assert_eq!((app.panel(), app.mode()), (prompt, Mode::Insert));
    let view = panes
        .iter()
        .find(|p| p.id == prompt)
        .unwrap()
        .input()
        .unwrap();
    let input = panes.iter().find(|p| p.id == prompt).unwrap();
    let (outer, margin) = input.frame.unwrap();
    assert_eq!(margin, 1);
    assert_eq!(input.bounds.x, outer.x + 2);
    assert_eq!(input.bounds.width + 4, outer.width);
    assert_eq!(
        input.bounds.y + input.bounds.height + 1,
        outer.y + outer.height
    );
    assert_eq!(view.placeholder, "Write a message…");
    run(
        &mut runtime,
        &mut app,
        Command::SetDraft {
            session,
            text: "first".into(),
        },
    );
    runtime.compose(&mut app, 100, 16);
    let Effect::Agent(Action::Submit(submission)) = run(&mut runtime, &mut app, Command::Submit)
    else {
        panic!("expected one submission")
    };
    assert_eq!(submission.run.session, session);
    assert_eq!(submission.text, "first");
    run(
        &mut runtime,
        &mut app,
        Command::SetDraft {
            session,
            text: "second".into(),
        },
    );
    assert_eq!(run(&mut runtime, &mut app, Command::Submit), Effect::None);
    runtime.update(
        &mut app,
        Msg::Agent(AgentEvent::turn(
            submission.run,
            Change::Started(naive_client::ConversationRef {
                provider: "test".into(),
                native_id: "a".into(),
            }),
        )),
    );
    assert_eq!(app.current().unwrap().draft, "second");
    assert_eq!(app.current().unwrap().turns.len(), 1);
}

#[test]
fn stale_composer_actions_cannot_submit_another_sessions_draft() {
    use naive_client::InputAction;
    let mut runtime = parse("").unwrap().runtime;
    let mut app = App::default();
    app.open("/a".into());
    let a = app.current().unwrap().id;
    app.open("/b".into());
    let b = app.current().unwrap().id;
    for session in [a, b] {
        run(
            &mut runtime,
            &mut app,
            Command::SetDraft {
                session,
                text: "unsent".into(),
            },
        );
    }
    runtime.compose(&mut app, 100, 16);
    run(&mut runtime, &mut app, Command::Insert);
    let old = app.panel();
    run(&mut runtime, &mut app, Command::Focus(a));
    run(&mut runtime, &mut app, Command::Insert);
    let stale = Command::Input(old, InputAction::Submit);
    assert_eq!(run(&mut runtime, &mut app, stale.clone()), Effect::None);
    runtime.compose(&mut app, 100, 16);
    assert_ne!(old, app.panel());
    assert_eq!(run(&mut runtime, &mut app, stale), Effect::None);
    assert!(
        app.sessions()
            .iter()
            .all(|s| s.turns.is_empty() && s.draft == "unsent")
    );
}

#[test]
fn draft_callbacks_are_explicit_and_fail_without_mutating_the_session() {
    for body in [
        "naive.sessions.submit(id); error('cancel')",
        "naive.sessions.submit(id); naive.sessions.focus(id)",
        "naive.sessions.submit(id + 1)",
        "naive.sessions.set_draft(id, 'changed'); naive.sessions.submit(id)",
    ] {
        let mut runtime = parse(&format!(
            r#"
            naive.ui.root(function(ctx)
              local id = ctx.active
              return naive.ui.input {{
                key = "draft", buffer = ctx.draft,
                on_submit = function(text) assert(text == "unsent"); {body} end,
              }}
            end)
        "#
        ))
        .unwrap()
        .runtime;
        let mut app = App::default();
        app.open("/a".into());
        let session = app.current().unwrap().id;
        run(
            &mut runtime,
            &mut app,
            Command::SetDraft {
                session,
                text: "unsent".into(),
            },
        );
        runtime.compose(&mut app, 70, 12);
        run(&mut runtime, &mut app, Command::Insert);
        assert_eq!(run(&mut runtime, &mut app, Command::Submit), Effect::None);
        assert!(app.notice().unwrap().contains("Lua"));
        assert!(app.current().unwrap().turns.is_empty());
        assert_eq!(app.current().unwrap().draft, "unsent");
    }
}

#[test]
fn splits_keep_identity_geometry_focus_and_history_across_sessions() {
    let config = parse("naive.g.mapleader = ','").unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/a".into());
    let a = app.current().unwrap().id;
    app.open("/b".into());
    let b = app.current().unwrap().id;
    let windows = |rt: &mut Runtime, app: &mut App, width, height| {
        rt.compose(app, width, height)
            .iter()
            .filter(|pane| app.panels.window(pane.id).is_some())
            .map(|pane| (pane.id, pane.bounds))
            .collect::<Vec<_>>()
    };
    let key = |rt: &mut Runtime, app: &mut App, keys| {
        assert_eq!(run(rt, app, window_key(&config.keymap, keys)), Effect::None);
    };
    let (left, full) = windows(&mut rt, &mut app, 120, 26)[0];
    let anchor = naive_client::Anchor {
        turn: 1,
        item: 1,
        offset: 3,
    };
    run(
        &mut rt,
        &mut app,
        Command::Read {
            window: left,
            session: b,
            anchor: Some(anchor),
        },
    );
    key(&mut rt, &mut app, "<C-w>v");
    let views = windows(&mut rt, &mut app, 120, 26);
    assert_eq!(views.len(), 2);
    let (right, bounds) = views[1];
    assert_eq!(app.panel(), right);
    assert_eq!(views[0].0, left);
    assert_eq!(views[0].1.width + 1 + bounds.width, full.width);
    assert_eq!(app.view_anchor(left, b), Some(anchor));
    assert_eq!(app.view_anchor(right, b), None);
    key(&mut rt, &mut app, "<C-w>+");
    let wide = windows(&mut rt, &mut app, 120, 26);
    assert!(wide[1].1.width > bounds.width);
    key(&mut rt, &mut app, "<C-w>x");
    let swapped = windows(&mut rt, &mut app, 120, 26);
    assert_eq!(swapped[0].0, right);
    assert_eq!(swapped[0].1.width, wide[1].1.width);
    key(&mut rt, &mut app, "<C-w>s");
    let three = windows(&mut rt, &mut app, 120, 26);
    assert_eq!(three.len(), 3);
    let bottom = app.panel();
    assert_eq!(three[1].0, bottom);
    assert_eq!(three[0].1.height + 1 + three[1].1.height, full.height);
    assert_eq!(windows(&mut rt, &mut app, 60, 8).len(), 1);
    let restored = windows(&mut rt, &mut app, 120, 26);
    assert_eq!(
        restored.iter().map(|w| w.0).collect::<Vec<_>>(),
        three.iter().map(|w| w.0).collect::<Vec<_>>()
    );
    assert_eq!(restored[0].1.height + 1 + restored[1].1.height, full.height);
    key(&mut rt, &mut app, "<C-w>z");
    assert_eq!(windows(&mut rt, &mut app, 120, 26), [(bottom, full)]);
    run(&mut rt, &mut app, Command::Focus(a));
    assert_eq!(windows(&mut rt, &mut app, 120, 26).len(), 1);
    assert_ne!(app.panel(), bottom);
    run(&mut rt, &mut app, Command::Focus(b));
    assert_eq!(windows(&mut rt, &mut app, 120, 26), [(bottom, full)]);
    assert_eq!(app.panel(), bottom);
    key(&mut rt, &mut app, "<C-w>z");
    let restored = windows(&mut rt, &mut app, 120, 26);
    assert_eq!(
        restored.iter().map(|w| w.0).collect::<Vec<_>>(),
        three.iter().map(|w| w.0).collect::<Vec<_>>()
    );
    assert_eq!(restored[0].1.height + 1 + restored[1].1.height, full.height);
    key(&mut rt, &mut app, "<C-w>c");
    assert_eq!(windows(&mut rt, &mut app, 120, 26), swapped);
    assert!(app.panels.get(bottom).is_none());
    run(
        &mut rt,
        &mut app,
        Command::Read {
            window: bottom,
            session: b,
            anchor: Some(anchor),
        },
    );
    assert_eq!(app.anchor(b), None);
    key(&mut rt, &mut app, "<C-w>c");
    assert_eq!(windows(&mut rt, &mut app, 120, 26), [(left, full)]);
    assert_eq!(app.saved_state().sessions[b.index()].anchor, Some(anchor));
    key(&mut rt, &mut app, "<C-w>c");
    assert_eq!(notification(&rt).as_deref(), Some("Only one window"));
    assert_eq!(app.notice(), None);
}

#[test]
fn declarative_conversation_views_have_typed_resources_and_independent_defaults() {
    let mut rt = parse(include_str!("../../../../../examples/windows.lua"))
        .unwrap()
        .runtime;
    let mut app = App::default();
    app.open("/a".into());
    let session = app.current().unwrap().id;
    let panes = rt.compose(&mut app, 100, 20);
    let (plan, live) = (panes[0].id, panes[1].id);
    assert_ne!(plan, live);
    let view = app.panels.window(plan).unwrap();
    assert_eq!(
        view.resource,
        naive_client::ResourceId::Conversation(session)
    );
    assert_eq!(view.anchor.unwrap().turn, 0);
    assert_eq!(app.panels.window(live).unwrap().resource, view.resource);
    assert_eq!(app.view_anchor(live, session), None);
    run(
        &mut rt,
        &mut app,
        Command::Read {
            window: plan,
            session,
            anchor: None,
        },
    );
    rt.compose(&mut app, 55, 20);
    let panes = rt.compose(&mut app, 100, 20);
    assert_eq!(panes[0].id, plan);
    assert_eq!(app.view_anchor(plan, session), None);
    assert!(app.notice().is_none());
}

#[test]
fn invalid_resources_and_keys_show_the_error() {
    for invalid in [
        "return ui.windows {key='bad', resource=ctx.draft}",
        "return ui.input {key='bad', buffer=ctx.session.conversation, on_submit=print}",
        "return ui.row {w,w}",
        "w.render = function() return ui.text('missing') end return w",
        "w.render = function(win) return ui.row {win:view(),win:view()} end return w",
        "w.render = function(win) return ui.row {win:view(),ui.surface(ctx.surfaces.prompt)} end return w",
        "return ui.windows {resource=ctx.session.conversation}",
    ] {
        let mut rt = parse(&format!(
            r#"
            local ui = naive.ui
            ui.root(function(ctx)
              local w = ui.windows {{ key='one', resource=ctx.session.conversation }}
              {invalid}
            end)
        "#
        ))
        .unwrap()
        .runtime;
        let mut app = App::default();
        app.open("/project".into());
        let panes = rt.compose(&mut app, 80, 20);
        assert!(
            panes[0].text().unwrap().lines[0].spans[0]
                .text
                .contains("Lua")
        );
        assert!(app.notice().unwrap().contains("Lua"));
    }
}

#[test]
fn lua_can_inspect_the_focused_window_and_reject_too_small_a_split() {
    let config = parse(
        r#"
        local resource
        naive.ui.root(function(ctx)
          resource = resource or ctx.session.conversation
          assert(resource == ctx.session.conversation and resource ~= ctx.draft)
          return naive.ui.windows { key = "only", resource = resource, follow = false }
        end)
        naive.keymap.set("n", "<leader>r", function()
          local w = naive.windows.current()
          assert(w.resource == resource and w.following and not w.zoomed)
          naive.notify(tostring(w.id))
        end)
    "#,
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/a".into());
    let id = rt.compose(&mut app, 40, 7)[0].id;
    run(&mut rt, &mut app, window_key(&config.keymap, "<C-w>s"));
    assert!(app.notice().unwrap().contains("Not enough space"));
    let panes = rt.compose(&mut app, 100, 20);
    assert_eq!(panes.len(), 1);
    assert_eq!(panes[0].id, id);
    run(&mut rt, &mut app, window_key(&config.keymap, " r"));
    assert_eq!(
        notification(&rt).expect("window"),
        id.get().to_string(),
        "{:?}",
        app.notice()
    );
    let split = naive_client::TerminalSplit {
        target: id,
        side_by_side: true,
    };
    let placement = naive_client::TerminalPlacement::NewSplit(split);
    assert_eq!(
        app.check_terminal_placement(placement),
        Err("Layout does not accept terminal splits")
    );
    assert!(
        app.show_terminal(
            naive_client::TerminalSpec {
                host: None,
                cwd: "/a".into(),
                argv: vec![]
            },
            placement
        )
        .is_err()
    );
    assert!(app.terminals().is_empty());
    assert_eq!(app.window_leaves().len(), 1);
    assert_eq!(app.panel(), id);
}

#[test]
fn terminal_windows_reuse_a_process_without_taking_the_conversation_anchor() {
    let config = parse("naive.g.mapleader = ','").unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/a".into());
    let session = app.current().unwrap().id;
    rt.compose(&mut app, 120, 26);
    let transcript = app.panel();
    let anchor = Some(naive_client::Anchor {
        turn: 2,
        item: 0,
        offset: 0,
    });
    run(
        &mut rt,
        &mut app,
        Command::Read {
            window: transcript,
            session,
            anchor,
        },
    );
    let open = || window_key(&config.keymap, "<C-w>e");
    let Effect::Open(request, path) = run(&mut rt, &mut app, open()) else {
        panic!()
    };
    let result = rt.update(&mut app, Msg::Resolved(request, Ok(path)));
    let Effect::Terminal(editor, naive_client::TerminalPlacement::Split(split)) = result.single()
    else {
        panic!()
    };
    assert_editor(&editor);
    assert_eq!(split.target, transcript);
    assert!(split.side_by_side);
    let size = app
        .show_terminal(
            editor.clone(),
            naive_client::TerminalPlacement::Split(split),
        )
        .unwrap()
        .unwrap();
    let id = app.panel();
    let panes = rt.compose(&mut app, 120, 26);
    assert!(panes.iter().any(|p| p.id == id && p.bounds == size));
    assert_eq!(app.mode(), Mode::Terminal);
    assert_eq!(app.window_terminal(id).map(|t| &t.spec), Some(&editor));
    assert_eq!(app.panels.transcript(), transcript);
    assert!(app.terminal_visible(app.terminals()[0].resource));
    let resource = app.terminals()[0].resource;
    run(&mut rt, &mut app, Command::Normal);
    assert_eq!(app.panel(), id);
    run(&mut rt, &mut app, window_key(&config.keymap, "<C-w>z"));
    assert!(
        !rt.compose(&mut app, 120, 26)
            .iter()
            .any(|p| p.id == transcript)
    );
    assert_eq!(app.anchor(session), anchor);
    run(&mut rt, &mut app, window_key(&config.keymap, "<C-w>c"));
    rt.compose(&mut app, 120, 26);
    assert_eq!(app.panel(), transcript);
    assert!(app.panels.get(id).is_none());
    assert!(!app.terminal_visible(app.terminals()[0].resource));
    assert_eq!(app.terminals()[0].resource, resource);
    assert_eq!(
        run(&mut rt, &mut app, open()),
        Effect::Terminal(
            editor.clone(),
            naive_client::TerminalPlacement::Resume(resource, Some(split))
        )
    );
    app.show_terminal(
        editor.clone(),
        naive_client::TerminalPlacement::Resume(resource, Some(split)),
    )
    .unwrap();
    let reopened = app.panel();
    assert_ne!(id, reopened);
    assert_eq!(app.panels.window(reopened).unwrap().resource, resource);
    rt.compose(&mut app, 120, 26);
    run(&mut rt, &mut app, Command::Normal);
    run(&mut rt, &mut app, Command::FocusPanel(transcript));
    assert_eq!(
        app.show_terminal(editor, naive_client::TerminalPlacement::Split(split)),
        Ok(None)
    );
    assert_eq!(app.panel(), reopened);
    assert_eq!(app.terminals().len(), 1);
    app.terminal_exited(app.terminals()[0].resource);
    let panes = rt.compose(&mut app, 120, 26);
    assert!(!panes.iter().any(|p| p.id == reopened));
    assert_eq!(app.panel(), transcript);
    assert_eq!(app.mode(), Mode::Normal);
    assert_eq!(app.anchor(session), anchor);
}

#[test]
fn terminal_split_rejects_stale_placement_and_retires_hidden_windows_on_exit() {
    let config = parse("").unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/b".into());
    let b = app.current().unwrap().id;
    app.open("/a".into());
    let a = app.current().unwrap().id;
    rt.compose(&mut app, 120, 26);
    let transcript = app.panel();
    let Effect::Open(request, path) = run(&mut rt, &mut app, window_key(&config.keymap, "<C-w>t"))
    else {
        panic!()
    };
    let Effect::Terminal(shell, naive_client::TerminalPlacement::Split(split)) = rt
        .update(&mut app, Msg::Resolved(request, Ok(path)))
        .single()
    else {
        panic!()
    };
    assert!(shell.argv.is_empty());
    assert!(!split.side_by_side);
    run(&mut rt, &mut app, Command::Focus(b));
    rt.compose(&mut app, 120, 26);
    assert!(
        app.show_terminal(shell.clone(), naive_client::TerminalPlacement::Split(split))
            .is_err()
    );
    assert!(app.terminals().is_empty());
    run(&mut rt, &mut app, Command::Focus(a));
    rt.compose(&mut app, 120, 26);
    app.show_terminal(shell, naive_client::TerminalPlacement::Split(split))
        .unwrap();
    let id = app.panel();
    rt.compose(&mut app, 120, 26);
    run(&mut rt, &mut app, Command::Normal);
    run(&mut rt, &mut app, window_key(&config.keymap, "<C-w>z"));
    run(&mut rt, &mut app, Command::Focus(b));
    rt.compose(&mut app, 120, 26);
    let other = app.panel();
    assert!(!app.terminal_visible(app.terminals()[0].resource));
    app.terminal_exited(app.terminals()[0].resource);
    assert_eq!(app.panel(), other);
    assert!(app.panels.window(id).is_none());
    run(&mut rt, &mut app, Command::Focus(a));
    rt.compose(&mut app, 120, 26);
    assert_eq!(app.panel(), transcript);
    rt.run_action(
        &mut app,
        "naive.eval",
        "run",
        "assert(not naive.windows.current().zoomed)",
    )
    .unwrap();
}

#[test]
fn lua_can_mount_a_live_terminal_without_a_session_and_detect_replacement() {
    let config = parse(
        r#"
        local ui = naive.ui
        ui.root(function(ctx)
            if #ctx.terminals == 0 then return ui.text("No terminal") end
            return ui.windows { key = "shell", resource = ctx.terminals[1].resource }
        end)
        naive.keymap.set("n", "r", function()
            local w = naive.windows.current()
            assert(w.resource == naive.terminals.list()[1].resource and w.following == nil)
        end)
    "#,
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    let shell = naive_client::TerminalSpec {
        host: None,
        cwd: "/a".into(),
        argv: vec![],
    };
    let mut previous = None;
    for _ in 0..2 {
        app.show_terminal(shell.clone(), naive_client::TerminalPlacement::Reuse)
            .unwrap();
        let resource = app.terminals()[0].resource;
        assert_ne!(Some(resource), previous);
        previous = Some(resource);
        run(&mut rt, &mut app, Command::ToggleTerminal);
        let id = rt.compose(&mut app, 80, 20)[0].id;
        assert_eq!(app.window_terminal(id).map(|t| &t.spec), Some(&shell));
        run(&mut rt, &mut app, window_key(&config.keymap, "r"));
        assert_eq!(app.notice(), None);
        rt.compose(&mut app, 80, 20);
        app.terminal_exited(app.terminals()[0].resource);
        assert_ne!(rt.compose(&mut app, 80, 20)[0].id, id);
        assert_eq!(app.notice(), None);
    }
}

#[test]
fn a_plugin_can_hide_a_keyed_terminal_tree_and_restore_its_zoom_and_focus() {
    use naive_client::{TerminalPlacement, TerminalSpec, TerminalSplit};
    let config = parse(
        r#"
        local ui = naive.ui
        local visible = true
        local tree = require("naive.panes").new("tool")
        local W = naive.windows
        W.before_split:add(function(event)
          if tree:get(event.key) ~= nil and (not event.candidate or tree:get(event.candidate) ~= nil) then
            event.handled = true
          end
        end)
        W.open_group:add(function(event)
          if event.target then
            tree:adopt(event.key, event.target, event.direction)
            event.cancelled = true
          end
        end)
        W.close_group:add(function(event)
          if tree:get(event.key) then
            tree:forget(event.key, function(split) naive.defer(0, function() W.release_split(split) end) end)
            event.cancelled = true
          end
        end)
        naive.keymap.set("n", "Q", function() visible = not visible end)
        naive.keymap.set("n", "Z", function() tree:zoom() end)
        ui.root(function(ctx)
          if not visible then
            assert(tree.zoomed and tree:get(tree.zoomed).resource == ctx.windows[tree.zoomed])
            return ui.text("Hidden")
          end
          if not tree.root then tree:adopt("tool", nil, nil, ctx.terminals[1].resource) end
          local node = tree:get(ctx.focused_group)
          if node and not node.resource then tree:bind(node.key, ctx.windows[node.key]) end
          return tree:render(ctx)
        end)
    "#,
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    let spec = TerminalSpec {
        host: None,
        cwd: "/work".into(),
        argv: vec![],
    };
    app.show_terminal(spec.clone(), TerminalPlacement::Reuse)
        .unwrap();
    run(&mut rt, &mut app, Command::ToggleTerminal);
    let left = rt.compose(&mut app, 100, 24)[0].id;
    let first = app.terminals()[0].resource;
    let split = TerminalSplit {
        target: left,
        side_by_side: true,
    };
    app.show_terminal(spec, TerminalPlacement::NewSplit(split))
        .unwrap();
    let right = rt.compose(&mut app, 100, 24)[1].id;
    run(&mut rt, &mut app, window_key(&config.keymap, "Z"));
    assert_eq!(rt.compose(&mut app, 100, 24).len(), 1);
    let toggle = || window_key(&config.keymap, "Q");
    run(&mut rt, &mut app, toggle());
    assert_ne!(rt.compose(&mut app, 100, 24)[0].id, right);
    assert_eq!(app.notice(), None);
    run(&mut rt, &mut app, toggle());
    let panes = rt.compose(&mut app, 100, 24);
    assert_eq!(panes.len(), 1);
    assert_eq!(panes[0].id, right);
    assert_eq!(app.panel(), right);
    assert_eq!(app.mode(), Mode::Terminal);
    run(&mut rt, &mut app, window_key(&config.keymap, "Z"));
    assert_eq!(rt.compose(&mut app, 100, 24)[0].id, left);
    app.terminal_exited(first);
    assert_eq!(
        rt.compose(&mut app, 100, 24)[0].id,
        right,
        "{:?}",
        app.notice()
    );
    assert_eq!(app.notice(), None);
}

#[test]
fn moving_a_divider_preserves_draft_input() {
    use naive_client::{Direction, WindowAction};
    let mut rt = parse("").unwrap().runtime;
    let mut app = App::default();
    app.open("/project".into());
    rt.compose(&mut app, 80, 24);
    rt.run_action(
        &mut app,
        "naive.eval",
        "run",
        "naive.windows.split('right')",
    )
    .unwrap();
    rt.compose(&mut app, 80, 24);
    run(&mut rt, &mut app, Command::Insert);
    let prompt = app.panel();
    rt.try_window_action(&mut app, WindowAction::ResizeCells(Direction::Left, 5))
        .unwrap();
    rt.compose(&mut app, 80, 24);
    assert_eq!((app.panel(), app.mode()), (prompt, Mode::Insert));
}

#[test]
fn terminal_resize_uses_cells_on_the_requested_axis_and_preserves_capture() {
    use naive_client::{Direction::*, TerminalSpec, TerminalSplit, WindowAction::*};
    let mut rt = parse("").unwrap().runtime;
    let mut app = App::default();
    app.open("/project".into());
    let bounds = |rt: &mut Runtime, app: &mut App| {
        let panes = rt.compose(app, 202, 45);
        panes.iter().find(|p| p.id == app.panel()).unwrap().bounds
    };
    let mut full = bounds(&mut rt, &mut app);
    full.height += rt
        .compose(&mut app, 202, 45)
        .iter()
        .find_map(|p| p.frame)
        .unwrap()
        .0
        .height;
    rt.run_action(
        &mut app,
        "naive.eval",
        "run",
        "naive.windows.split('right')",
    )
    .unwrap();
    let right = bounds(&mut rt, &mut app);
    let split = TerminalSplit {
        target: app.panel(),
        side_by_side: false,
    };
    let shell = TerminalSpec {
        host: None,
        cwd: "/project".into(),
        argv: vec![],
    };
    app.show_terminal(shell, naive_client::TerminalPlacement::Split(split))
        .unwrap();
    let before = bounds(&mut rt, &mut app);
    let terminal = app.panel();
    rt.try_window_action(&mut app, ResizeCells(Left, 1))
        .unwrap();
    rt.try_window_action(&mut app, ResizeCells(Up, 3)).unwrap();
    let resized = bounds(&mut rt, &mut app);
    assert_eq!(resized.width, right.width + 1);
    assert_eq!(resized.height, before.height + 3);
    assert_eq!(resized.x + 1, right.x);
    assert_eq!(resized.y + 3, before.y);
    rt.try_zoom(&mut app).unwrap();
    assert_eq!(bounds(&mut rt, &mut app), full);
    rt.try_window_action(&mut app, ResizeCells(Left, 2))
        .unwrap();
    let wider = bounds(&mut rt, &mut app);
    assert_eq!((wider.x + 2, wider.width - 2), (full.x, full.width));
    assert!(rt.try_window_action(&mut app, ResizeCells(Up, 2)).is_err());
    rt.try_window_action(&mut app, ResizeCells(Right, 2))
        .unwrap();
    assert_eq!(bounds(&mut rt, &mut app), full);
    rt.try_zoom(&mut app).unwrap();
    assert_eq!(bounds(&mut rt, &mut app), resized);
    rt.try_window_action(&mut app, ResizeCells(Down, u16::MAX))
        .unwrap();
    assert_eq!(bounds(&mut rt, &mut app).height, 4);
    assert!(
        rt.try_window_action(&mut app, ResizeCells(Down, 1))
            .is_err()
    );
    assert_eq!(app.panel(), terminal);
    assert_eq!(app.mode(), Mode::Terminal);
    assert_eq!(app.notice(), None);
}

#[test]
fn footer_can_inspect_streaming_items_and_follow_its_own_window() {
    let config = parse(
        r#"
        naive.ui.root(function(ctx)
          return naive.ui.windows { key = "history", resource = ctx.session.conversation, follow = false }
        end)
        local old, failed
        naive.transcript.footer = function(ctx)
          if fail then
            failed = assert(ctx.follow)
            error("footer failed")
          end
          old = old or assert(ctx.follow)
          local turn, id, bytes = ctx.latest_item("message")
          local _, tool = ctx.latest_item("command")
          assert(not tool)
          return { ("%s %s %s"):format(ctx.follow and "paused" or "live", id, bytes) }
        end
        naive.keymap.set("n", "<leader>r", function() old() end)
        naive.keymap.set("n", "<leader>T", function() failed() end)
    "#,
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/work".into());
    let session = app.current().unwrap().id;
    run(
        &mut rt,
        &mut app,
        Command::SetDraft {
            session,
            text: "hello\n".repeat(40),
        },
    );
    let Effect::Agent(Action::Submit(submission)) = run(&mut rt, &mut app, Command::Submit) else {
        panic!("expected submission")
    };
    let window = rt.compose(&mut app, 100, 20)[0].id;
    let footer = |rt: &mut Runtime, app: &mut App| {
        rt.compose(app, 50, 10)
            .iter()
            .find_map(|p| p.text())
            .unwrap()
            .lines[0]
            .spans[0]
            .text
            .clone()
    };
    assert_eq!(footer(&mut rt, &mut app), "paused nil nil");
    rt.lua.load("fail = true").exec().unwrap();
    assert!(footer(&mut rt, &mut app).contains("footer failed"));
    rt.lua.load("fail = false").exec().unwrap();
    rt.update(
        &mut app,
        Msg::Agent(AgentEvent::turn(
            submission.run,
            Change::Delta {
                item: "answer".into(),
                text: "sí".into(),
            },
        )),
    );
    assert_eq!(footer(&mut rt, &mut app), "paused answer 3");
    run(&mut rt, &mut app, leader_callback(&config.keymap, 'T'));
    assert_eq!(footer(&mut rt, &mut app), "paused answer 3");
    rt.cover(&mut app);
    run(&mut rt, &mut app, window_key(&config.keymap, " r"));
    assert!(app.reading(window, session));
    assert_eq!(rt.compose(&mut app, 100, 20)[0].id, window);
    run(&mut rt, &mut app, window_key(&config.keymap, " r"));
    assert_eq!(footer(&mut rt, &mut app), "live answer 3");
}

fn render_item(mut rt: Runtime, item: naive_client::Item, width: u16) -> String {
    rt.lua.load("naive.ui.root(function(ctx) return naive.ui.windows{key='test',resource=ctx.session.conversation} end)").exec().unwrap();
    let mut app = App::default();
    app.open("/work".into());
    let session = app.current().unwrap().id;
    run(
        &mut rt,
        &mut app,
        Command::SetDraft {
            session,
            text: "test".into(),
        },
    );
    let Effect::Agent(Action::Submit(s)) = run(&mut rt, &mut app, Command::Submit) else {
        panic!()
    };
    rt.update(
        &mut app,
        Msg::Agent(AgentEvent::turn(
            s.run,
            Change::Item(naive_client::ItemSnapshot {
                id: item.id,
                info: item.info,
                text: Some(item.text),
            }),
        )),
    );
    rt.compose(&mut app, width, 24)[0]
        .document()
        .unwrap()
        .rows
        .iter()
        .flat_map(|r| &r.line.spans)
        .map(|s| s.text.as_str())
        .collect()
}

#[test]
fn transcript_renderers_receive_only_metadata_and_fail_locally() {
    use naive_client::{Item, ItemInfo, ItemStatus};
    let runtime = parse(
        r#"
        naive.transcript.register("build",function(item,view)
            assert(item.text == nil and item.id == "compile" and item.status == "running")
            assert(view.width == 70)
            if view.expanded then error("bad renderer") end
            return {summary = {naive.ui.span(item.title,"info")}}
        end)
    "#,
    )
    .unwrap()
    .runtime;
    let item = Item {
        id: "compile".into(),
        text: "private output".into(),
        revision: 1,
        info: ItemInfo {
            kind: "build".into(),
            status: ItemStatus::Running,
            title: "Building".into(),
            data: Default::default(),
        },
    };
    let text = render_item(runtime, item, 70);
    assert!(
        text.contains("Building") && text.contains("bad renderer"),
        "{text}"
    );
    assert!(!text.contains("private output"), "{text}");
}

#[test]
fn lua_chooses_formats_and_can_use_them_in_dialogs() {
    let config = parse(
        r#"
        naive.transcript.formats.build = "diff"
        naive.transcript.formats.message = nil
        naive.transcript.formats.edit = "unknown"
        naive.keymap.set("n", "P", function()
          naive.ui.float({ render = function()
            local lines = naive.ui.markdown("a **b**\n```\nx\n```", 6)
            return { width = 6, height = 5, view = naive.ui.text(lines) }
          end })
        end)"#,
    )
    .unwrap();
    let key = window_key(&config.keymap, "P");
    let (mut runtime, mut app) = (config.runtime, App::default());
    runtime.lua.load("assert(naive.transcript.formats.build=='diff' and naive.transcript.formats.message==nil and naive.transcript.formats.edit=='unknown')").exec().unwrap();
    run(&mut runtime, &mut app, key);
    let view = runtime.float(&mut app, 80, 24).unwrap();
    let FloatNode::Text { lines, .. } = &view.views[0].1 else {
        panic!()
    };
    assert!(lines[0].spans[1].bold && lines[0].spans[1].text == "b");
    let code = lines.last().unwrap();
    assert_eq!(code.background.as_deref(), Some("code"));
    let text: String = code.spans.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(text, " x    ");
}

#[test]
fn tool_body_formats_cross_the_lua_boundary_and_fall_back_on_error() {
    use naive_client::{Item, ItemInfo, ItemStatus};
    let runtime = parse(
        r#"
        naive.transcript.bodies.build = function(item, view)
          assert(item.text == nil and view.width == 40)
          if not view.expanded then error("bad preview") end
          return {format = "code", language = "json"}
        end
        naive.transcript.formats.build = "markdown"
    "#,
    )
    .unwrap()
    .runtime;
    let item = Item {
        id: "call".into(),
        text: "private output".into(),
        revision: 1,
        info: ItemInfo {
            kind: "build".into(),
            status: ItemStatus::Failed,
            title: "Shell   cargo test".into(),
            data: r#"{"command":"cargo test", "exit_code":101, "duration_ms":1234}"#
                .parse()
                .unwrap(),
        },
    };
    let text = render_item(runtime, item, 40);
    assert!(
        text.contains("Shell") && text.contains("exit 101") && text.contains("bad preview"),
        "{text}"
    );
    assert!(!text.contains("private output"), "{text}");
}

#[test]
fn lazy_item_data_preserves_table_semantics_mutation_pairs_and_json_encode() {
    use naive_client::{Item, ItemInfo, ItemStatus};
    let source = r#"
        naive.transcript.register("tool", function(item, view)
          if view.expanded then return {summary="Expanded"} end
          assert(type(item.data) == "table")
          assert(item.data.tool == "demo")
          assert(item.data.missing == nil)
          -- Mutating a nested array persists across accesses.
          assert(#item.data.list == 2)
          item.data.list[2] = nil
          assert(item.data.list[1] == "a" and item.data.list[2] == nil)
          -- Deleting a previously-read top-level field stays nil.
          item.data.tool = nil
          assert(item.data.tool == nil)
          -- Adding a field and iterating via pairs sees all remaining entries.
          item.data.added = 7
          local seen = {}
          for k, v in pairs(item.data) do seen[k] = v end
          assert(seen.tool == nil and seen.added == 7 and seen.nested.ok == true)
          local encoded = naive.json.decode(naive.json.encode(item.data))
          assert(encoded.added == 7 and encoded.nested.ok == true and encoded.tool == nil)
          return { summary = { { text = "ok", style = "info" } } }
        end)
        naive.transcript.register("command", function(item)
          -- Encoding a completely untouched lazy table materializes every key.
          local encoded = naive.json.decode(naive.json.encode(item.data))
          assert(encoded.command == "ls" and encoded.deep.n == 3)
          return { summary = { { text = "encoded", style = "info" } } }
        end)
    "#;
    let runtime = parse(source).unwrap().runtime;
    let tool = Item {
        id: "t1".into(),
        text: String::new(),
        revision: 1,
        info: ItemInfo {
            kind: "tool".into(),
            status: ItemStatus::Completed,
            title: "demo".into(),
            data: r#"{"tool":"demo","list":["a","b"],"nested":{"ok":true}}"#
                .parse()
                .unwrap(),
        },
    };
    let text = render_item(parse(source).unwrap().runtime, tool, 80);
    assert!(text.contains("ok"), "{text}");

    let cmd = Item {
        id: "c1".into(),
        text: String::new(),
        revision: 1,
        info: ItemInfo {
            kind: "command".into(),
            status: ItemStatus::Completed,
            title: "ls".into(),
            data: r#"{"command":"ls","deep":{"n":3}}"#.parse().unwrap(),
        },
    };
    assert!(render_item(runtime, cmd, 80).contains("encoded"));
}

#[test]
fn shell_tabs_keep_their_own_splits_and_return_to_the_original_draft() {
    let config = parse("").unwrap();
    let mut app = App::default();
    let mut rt = config.runtime;
    app.open("/alpha".into());
    let alpha = app.current().unwrap().id;
    rt.compose(&mut app, 100, 24);
    run(&mut rt, &mut app, Command::Insert);
    run(
        &mut rt,
        &mut app,
        Command::SetDraft {
            session: alpha,
            text: "unfinished".into(),
        },
    );
    let key = |keys| window_key(&config.keymap, keys);
    let open = |rt: &mut Runtime, app: &mut App, keys| {
        let effect = run(rt, app, key(keys));
        let effect = match effect {
            Effect::Open(serial, path) => rt.update(app, Msg::Resolved(serial, Ok(path))).single(),
            other => other,
        };
        let Effect::Terminal(spec, placement) = effect else {
            panic!("expected terminal {effect:?}")
        };
        assert_eq!(spec.cwd.to_str(), Some("/alpha"));
        app.show_terminal(spec, placement).unwrap();
        rt.compose(app, 100, 24);
        assert_eq!(app.mode(), Mode::Terminal);
        app.window_terminal(app.panel()).unwrap().resource
    };
    let first = open(&mut rt, &mut app, "<prefix>c");
    let right = open(&mut rt, &mut app, "<prefix>%");
    assert_ne!(first, right);
    let right_id = app.panel();
    assert!(app.terminal_visible(first));
    run(&mut rt, &mut app, key("<prefix>z"));
    rt.compose(&mut app, 100, 24);
    assert!(!app.terminal_visible(first));
    let next = open(&mut rt, &mut app, "<prefix>c");
    assert_ne!(next, right);
    run(&mut rt, &mut app, key("<prefix>L"));
    rt.compose(&mut app, 100, 24);
    assert_eq!(app.panel(), right_id);
    assert!(!app.terminal_visible(first));
    run(&mut rt, &mut app, Command::ToggleTerminal);
    rt.compose(&mut app, 100, 24);
    assert!(app.terminal_visible(next));
    run(&mut rt, &mut app, Command::ToggleTerminal);
    rt.compose(&mut app, 100, 24);
    assert_eq!(app.panel(), right_id);
    assert!(!app.terminal_visible(first));
    app.open("/beta".into());
    rt.compose(&mut app, 100, 24);
    assert_eq!(app.terminal_windows().count(), 3);
    assert_eq!(
        rt.lua
            .load(format!("return #naive.tabs.list({})", alpha.index() + 1))
            .eval::<usize>()
            .unwrap(),
        3
    );
    assert!(!app.terminal_visible(right) && !app.terminal_visible(next));
    run(&mut rt, &mut app, Command::Alternate);
    rt.compose(&mut app, 100, 24);
    assert_eq!(app.panel(), right_id);
    assert_eq!(app.mode(), Mode::Terminal);
    app.terminal_exited(next);
    rt.compose(&mut app, 100, 24);
    assert_eq!(app.panel(), right_id);
    app.terminal_exited(right);
    rt.compose(&mut app, 100, 24);
    assert_eq!(app.window_terminal(app.panel()).unwrap().resource, first);
    assert_eq!(app.mode(), Mode::Terminal);
    run(&mut rt, &mut app, key("<prefix>1"));
    rt.compose(&mut app, 100, 24);
    assert_eq!(app.mode(), Mode::Insert);
    assert_eq!(app.panel(), app.panels.prompt());
    assert_eq!(app.current().unwrap().draft, "unfinished");
    run(&mut rt, &mut app, key("<prefix>2"));
    rt.compose(&mut app, 100, 24);
    run(&mut rt, &mut app, key("<prefix>X"));
    rt.compose(&mut app, 100, 24);
    assert_eq!(app.terminal_windows().count(), 0);
    assert_eq!(app.terminals()[0].resource, first);
    assert_eq!(app.mode(), Mode::Insert);
}

#[test]
fn terminal_tabs_without_an_agent_support_splits_and_exit_in_any_order() {
    use naive_client::{TerminalPlacement::*, TerminalSpec, TerminalSplit};
    let mut rt = parse("").unwrap().runtime;
    let mut app = App::default();
    let spec = TerminalSpec {
        host: None,
        cwd: "/tmp".into(),
        argv: vec![],
    };
    rt.bind_hooks(&mut app);
    app.show_terminal(spec.clone(), Window).unwrap();
    rt.compose(&mut app, 100, 24);
    let first = app.terminals()[0].resource;
    let split = TerminalSplit {
        target: app.panel(),
        side_by_side: false,
    };
    app.show_terminal(spec.clone(), NewSplit(split)).unwrap();
    rt.compose(&mut app, 100, 24);
    let second = app.terminals()[0].resource;
    assert!(app.terminal_visible(first) && app.terminal_visible(second));
    app.show_terminal(spec.clone(), Resume(first, None))
        .unwrap();
    rt.compose(&mut app, 100, 24);
    assert_eq!(app.window_terminal(app.panel()).unwrap().resource, first);
    assert_eq!(app.mode(), Mode::Terminal);
    app.show_terminal(spec, Window).unwrap();
    let last = app.terminals()[0].resource;
    rt.compose(&mut app, 100, 24);
    app.terminal_exited(first);
    app.terminal_exited(second);
    rt.compose(&mut app, 100, 24);
    assert_eq!(app.terminal_windows().count(), 1);
    assert_eq!(app.window_terminal(app.panel()).unwrap().resource, last);
    app.terminal_exited(last);
    rt.compose(&mut app, 100, 24);
    assert_eq!(app.terminal_windows().count(), 0);
    assert_eq!(app.mode(), Mode::Normal);
    assert!(app.sessions().is_empty());
}

#[test]
fn shell_startup_after_a_composed_frame_keeps_only_the_shell_tab() {
    let mut rt = parse(r#"naive.g.default_tab = "shell""#).unwrap().runtime;
    let mut app = App::default();
    rt.bind_hooks(&mut app);
    let Effect::Terminal(spec, placement) = app.open("/alpha".into()) else {
        panic!()
    };
    rt.compose(&mut app, 100, 24);
    app.show_terminal(spec, placement).unwrap();
    rt.compose(&mut app, 100, 24);
    assert!(
        rt.lua
            .load("return naive.tabs.shell_only(1) and naive.tabs.count() == 1")
            .eval::<bool>()
            .unwrap()
    );
    assert!(app.focused_terminal().is_some());
    assert_eq!(app.mode(), Mode::Terminal);
}

#[test]
fn shell_exit_renumbers_the_agent_and_the_last_exit_leaves_a_usable_prompt() {
    let config = parse(r#"naive.g.default_tab = "shell""#).unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    rt.bind_hooks(&mut app);
    let key = |keys| window_key(&config.keymap, keys);
    let Effect::Terminal(spec, placement) = app.open("/alpha".into()) else {
        panic!()
    };
    app.show_terminal(spec.clone(), placement).unwrap();
    let first = app.terminals()[0].resource;
    app.show_terminal(spec, naive_client::TerminalPlacement::Window)
        .unwrap();
    let second = app.terminals()[0].resource;
    run(&mut rt, &mut app, key("<prefix>ac"));
    run(&mut rt, &mut app, key("<prefix>2"));
    app.terminal_exited(first);
    rt.compose(&mut app, 100, 24);
    assert_eq!(app.window_terminal(app.panel()).unwrap().resource, second);
    run(&mut rt, &mut app, Command::ToggleTerminal);
    rt.compose(&mut app, 100, 24);
    assert_eq!(app.terminal_windows().count(), 1);
    assert!(!app.terminal_layout());
    run(&mut rt, &mut app, key("<prefix>X"));
    app.terminal_exited(second);
    rt.compose(&mut app, 100, 24);
    assert_eq!(app.terminal_windows().count(), 0);
    assert_eq!(app.panel(), app.panels.prompt());
    assert_eq!(app.mode(), Mode::Insert);
    assert!(matches!(app.open("/alpha".into()), Effect::Connect(..)));
}

#[test]
fn shell_first_respects_saved_drafts_and_side_chats() {
    let mut app = App::default();
    app.open("/work".into());
    let session = app.current().unwrap().id;
    app.dispatch(Command::SetDraft {
        session,
        text: "unfinished".into(),
    });
    let (mut app, first) = App::restore(app.saved_state());
    let rt = parse(r#"naive.g.default_tab = "shell""#).unwrap().runtime;
    rt.bind_hooks(&mut app);
    assert!(matches!(app.dispatch(first), Effect::Connect(..)));
    assert_eq!(app.current().unwrap().draft, "unfinished");
    app.dispatch(Command::SetDraft {
        session,
        text: String::new(),
    });
    assert!(matches!(app.open("/work".into()), Effect::Connect(..)));
    assert!(matches!(
        app.create_child(session, Default::default()).unwrap().1,
        Effect::Connect(..)
    ));
    assert_eq!(app.mode(), Mode::Insert);
}

#[test]
fn passive_views_fit_the_screen_without_opening_an_editor() {
    let mut config = parse(
        r#"
        local ui = naive.ui
        close_hint = ui.float { focusable = false, render = function(ctx)
          assert(ctx.width == 40 and ctx.height == 10 and ctx.elapsed_ms >= 0)
          assert(#naive.sessions.list() == 1)
          return { x = 50, y = 20, width = 8, height = 1, view = ui.text("Hint") }, 42
        end }
    "#,
    )
    .unwrap();
    let mut app = App::default();
    let runtime = &mut config.runtime;
    app.open("/work".into());
    let (views, delay) = runtime.passive_floats(&mut app, 40, 10, None);
    assert_eq!(
        views[0].bounds,
        Bounds {
            x: 32,
            y: 9,
            width: 8,
            height: 1
        }
    );
    assert_eq!(delay, Some(std::time::Duration::from_millis(42)));
    runtime
        .lua
        .load(
            r#"
        naive.ui.float { focusable = false, width = 8, height = 1, view = naive.ui.field {} }
        naive.ui.float { focusable = false, anchor = "bottom-right", x = 2, y = 1,
          width = 12, height = 1, view = naive.ui.text("Visible") }
    "#,
        )
        .exec()
        .unwrap();
    let (views, _) = runtime.passive_floats(&mut app, 40, 10, None);
    assert_eq!(views.len(), 2);
    assert_eq!((views[1].bounds.x, views[1].bounds.y), (26, 8));
    runtime
        .lua
        .load("close_hint(); close_hint()")
        .exec()
        .unwrap();
    let (views, delay) = runtime.passive_floats(&mut app, 40, 10, None);
    assert_eq!(views.len(), 1);
    assert_eq!(delay, None);
    assert!(app.notice().unwrap().contains("input fields"));
    assert!(app.float().is_none());
}

#[test]
fn list_keys_are_local_and_can_move_the_cursor_by_id() {
    let config = parse(
        r#"
        naive.keymap.set("n", "q", "<Cmd>quit<CR>")
        local ui = naive.ui
        ui.root(function(ctx)
          local view=require("naive.ui.rows").view(ctx.session.conversation,"search", {
            ["]c"]={function(row,c,v) assert(row.id=="1") v:jump(c,"next") end},
            ["<Tab>"]={function(row,c,v) assert(row.id=="next") v:jump(c,"1") end},
            q={function() naive.notify("local") end},
          })
          return ui.row { ui.text("Chat"), view:document({
            {id="1",text={ui.span("1")},background="diff.added"},
            {id="next",text={ui.span("next")}},
          },{key="search",focus_on_click=true}) }
        end)
    "#,
    )
    .unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    app.keymap = config.keymap;
    app.open("/a".into());
    let panes = runtime.compose(&mut app, 100, 16);
    let (chat, panel) = (panes[0].id, panes[1].id);
    let first = &panes[1].document().unwrap().rows[0];
    assert_eq!(first.line.background.as_deref(), Some("diff.added"));
    let next = panes[1].document().unwrap().rows[1].key.clone();
    let first = first.key.clone();
    run(
        &mut runtime,
        &mut app,
        Command::ClickItem(panel, first.clone(), 0),
    );
    assert_eq!(app.panel(), panel);
    let mut keys = naive_client::PendingKeys::default();
    let global = |_| Some(Command::Quit);
    assert!(keys.push_for(&app, ']', global).is_none());
    let jump = keys.push_for(&app, 'c', global).unwrap();
    run(&mut runtime, &mut app, jump);
    runtime.compose(&mut app, 100, 16);
    let cursor = |app: &App| {
        app.panels
            .get(panel)
            .unwrap()
            .list()
            .as_ref()
            .unwrap()
            .cursor
            .clone()
    };
    assert_eq!(cursor(&app), Some(next));
    let tab = keys.push_for(&app, '\t', global).unwrap();
    run(&mut runtime, &mut app, tab);
    runtime.compose(&mut app, 100, 16);
    assert_eq!(cursor(&app), Some(first));
    assert!(keys.push_for(&app, ']', global).is_none());
    let result = keys.push_for(&app, 's', global);
    assert!(matches!(result, Some(Command::ReaderAction(..))));
    assert!(matches!(
        keys.push_for(&app, 'q', global),
        Some(Command::ReaderAction(..))
    ));
    assert!(keys.push_for(&app, ']', global).is_none());
    run(&mut runtime, &mut app, Command::FocusPanel(chat));
    assert!(keys.push_for(&app, 'c', global).is_none());
    assert!(matches!(
        keys.push_for(&app, 'q', global),
        Some(Command::Quit)
    ));
    assert!(keys.push_for(&app, '\t', global).is_none());
}

#[test]
fn plugin_windows_scope_widget_identity_and_retire_children_with_their_owner() {
    let config = parse(include_str!("../../../../../examples/results.lua")).unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/a".into());
    rt.compose(&mut app, 140, 30);
    run(&mut rt, &mut app, leader_callback(&config.keymap, 'T'));
    rt.compose(&mut app, 140, 30);
    let first = app.panel();
    let owner = app.panels.owner(first);
    let resource = app.panels.window(owner).unwrap().resource;
    assert!(matches!(resource, naive_client::ResourceId::Plugin(..)));
    move_to(&mut rt, &mut app, "cases", "Restore the last tab");
    let selected = |rt: &mut Runtime, app: &mut App| {
        let panes = rt.compose(app, 140, 30);
        cursor_item(
            panes
                .iter()
                .find(|p| p.id == app.panel())
                .unwrap()
                .document()
                .unwrap(),
        )
        .unwrap()
        .to_owned()
    };
    assert_eq!(selected(&mut rt, &mut app), "Restore the last tab");
    run(&mut rt, &mut app, window_key(&config.keymap, "<C-w>s"));
    rt.compose(&mut app, 140, 30);
    let second = app.panel();
    let other = app.panels.owner(second);
    assert_ne!(owner, other);
    assert_ne!(first, second);
    assert_eq!(
        resource,
        app.panels
            .window(other)
            .unwrap_or_else(|| panic!("{:?}", app.notice()))
            .resource
    );
    assert_ne!(selected(&mut rt, &mut app), "Restore the last tab");
    run(&mut rt, &mut app, window_key(&config.keymap, "<C-w>z"));
    rt.compose(&mut app, 140, 30);
    assert!(app.panels.get(first).is_some());
    run(&mut rt, &mut app, Command::FocusPanel(first));
    assert_eq!(app.panel(), second);
    run(&mut rt, &mut app, window_key(&config.keymap, "<C-w>c"));
    rt.compose(&mut app, 140, 30);
    assert_eq!(app.panel(), first);
    assert_eq!(selected(&mut rt, &mut app), "Restore the last tab");
    assert!(app.panels.get(other).is_none() && app.panels.get(second).is_none());
    let old = app.current().unwrap().id;
    app.open("/b".into());
    assert!(app.delete(old));
    assert!(app.panels.get(owner).is_none() && app.panels.get(first).is_none());
}

#[test]
fn plugin_split_survives_the_exit_of_its_terminal_tab_root() {
    terminal_tab_exit(false, false);
}

#[test]
fn plugin_float_becomes_a_regular_leaf_on_terminal_exit() {
    terminal_tab_exit(true, false);
}

#[test]
fn migrated_terminal_exit_preserves_split_and_overlay() {
    terminal_tab_exit(false, true);
    terminal_tab_exit(true, true);
}

fn terminal_tab_exit(floating: bool, bundled: bool) {
    use naive_client::{TerminalPlacement, TerminalSpec};
    let layout = if bundled {
        ""
    } else {
        r#"naive.ui.root(function(ctx) return naive.ui.windows{key="test",resource=ctx.session.conversation} end)"#
    };
    let config = parse(&format!(
        r#"{}
        {layout}
        naive.keymap.set("n","<leader>F",function()
            naive.windows.place(naive.windows.current().id,{{float=true}})
        end)"#,
        include_str!("../../../../../examples/results.lua")
    ))
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/a".into());
    rt.compose(&mut app, 130, 25);
    app.show_terminal(
        TerminalSpec {
            host: None,
            cwd: "/a".into(),
            argv: vec![],
        },
        TerminalPlacement::Window,
    )
    .unwrap();
    rt.compose(&mut app, 130, 25);
    let resource = app.terminals()[0].resource;
    run(&mut rt, &mut app, Command::Normal);
    run(&mut rt, &mut app, leader_callback(&config.keymap, 'T'));
    rt.compose(&mut app, 130, 25);
    let list = app.panel();
    assert!(app.panels.get(list).unwrap().list().is_some());
    let owner = app.panels.owner(list);
    if floating {
        run(&mut rt, &mut app, leader_callback(&config.keymap, 'F'));
        rt.compose(&mut app, 131, 25);
        if bundled {
            assert!(
                rt.lua
                    .load("return naive.tabs.tree():parent(naive.tabs.key()).kind == 'overlay'")
                    .eval::<bool>()
                    .unwrap()
            );
        } else {
            assert!(app.panels.window(owner).unwrap().floating);
        }
    }
    assert!(app.terminal_visible(resource));
    app.terminal_exited(resource);
    let panes = rt.compose(&mut app, 130, 25);
    assert!(!app.panels.window(owner).unwrap().floating);
    assert!(
        panes
            .iter()
            .any(|pane| pane.id == list && pane.document().is_some())
    );
    assert_eq!(app.panel(), list);
    assert_eq!(app.mode(), Mode::Normal);
    if bundled {
        assert!(
            rt.lua
                .load("return naive.tabs.tree():parent(naive.tabs.key()).kind == 'tabs'")
                .eval::<bool>()
                .unwrap()
        );
    }
    run(&mut rt, &mut app, window_key(&config.keymap, "<C-w>c"));
    rt.compose(&mut app, 130, 25);
    assert!(app.panels.get(list).is_none());
    assert_eq!(app.panel(), app.panels.transcript());
}

#[test]
fn windows_open_shares_one_live_terminal_between_tabs_and_rejects_retired_handles() {
    use naive_client::{TerminalPlacement, TerminalSpec};
    let config = parse(
        r#"
        naive.keymap.set("n", "<leader>T", function()
          term = term or naive.terminals.list()[1].resource
          assert(term.kind == "terminal")
          naive.windows.open(term, { split = "right" })
        end)
        naive.keymap.set("n", "<leader>U", function()
          naive.windows.open(term, { tab = true })
        end)
    "#,
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/work".into());
    rt.compose(&mut app, 120, 30);
    let home = app.panel();
    app.show_terminal(
        TerminalSpec {
            host: None,
            cwd: "/work".into(),
            argv: vec![],
        },
        TerminalPlacement::Reuse,
    )
    .unwrap();
    let resource = app.terminals()[0].resource;
    let group = app.terminal_windows().next().unwrap().0.to_owned();
    app.release_window(&group).unwrap();
    let open = || leader_callback(&config.keymap, 'T');
    for _ in 0..2 {
        run(&mut rt, &mut app, Command::Normal);
        assert_eq!(run(&mut rt, &mut app, open()), Effect::None);
        rt.compose(&mut app, 120, 30);
        assert_eq!(app.window_leaves().len(), 2, "{:?}", app.notice());
        assert_eq!(app.window_terminal(app.panel()).unwrap().resource, resource);
        assert_eq!(app.mode(), Mode::Terminal);
    }
    let first = app.panel();
    run(&mut rt, &mut app, Command::Normal);
    run(&mut rt, &mut app, leader_callback(&config.keymap, 'U'));
    rt.compose(&mut app, 120, 30);
    assert_ne!(first, app.panel());
    assert_eq!(app.window_terminal(app.panel()).unwrap().resource, resource);
    assert_eq!(app.terminals().len(), 1);
    assert_eq!(app.window_leaves().iter().filter(|w| w.visible).count(), 1);
    let second = app.panel();
    let split = naive_client::TerminalSplit {
        target: second,
        side_by_side: true,
    };
    let shell = app.terminals()[0].spec.clone();
    assert_eq!(
        app.show_terminal(shell, TerminalPlacement::Split(split)),
        Ok(None)
    );
    let panes = rt.compose(&mut app, 120, 30);
    assert_eq!(app.panel(), second);
    assert!(panes.iter().any(|p| p.id == second));
    assert!(!panes.iter().any(|p| p.id == first));
    assert_eq!(app.window_leaves().iter().filter(|w| w.visible).count(), 1);
    app.terminal_exited(resource);
    rt.compose(&mut app, 120, 30);
    assert_eq!(app.panel(), home);
    run(&mut rt, &mut app, open());
    assert!(app.notice().unwrap().contains("Terminal has exited"));
    assert_eq!(app.window_leaves().len(), 1);
}

#[test]
fn restart_keeps_a_hidden_replacement_when_the_next_shell_reuses_its_native_key() {
    use naive_client::{TerminalPlacement, TerminalSpec};
    let plugin = r#"
        naive.resources.register("reports", {
          open = function()
            return { render = function(win)
              rendered = { group = win.group, uri = win.resource.uri, label = win.state.label }
              return require("naive.ui.rows").view(win.resource, "report"):document(
                {{ id = "label", text = {naive.ui.span(win.state.label)} }}, {key = "report"})
            end }
          end,
          save = function(state) return state.label end,
          restore = function(_, label) return { state = { label = label } } end,
        })
        naive.keymap.set("n", "<leader>R", function()
          local win = naive.windows.current()
          assert(win.group == "tab:1" and win.resource.kind == "terminal")
          local report = naive.resources.get_or_create { uri = "reports://saved" }
          naive.windows.open(report, { replace = win.id, state = { label = "Saved report" } })
        end)
        naive.keymap.set("n", "<leader>U", function() naive.restart() end)
    "#;
    let shell = |rt: &mut Runtime, app: &mut App| {
        app.show_terminal(
            TerminalSpec {
                host: None,
                cwd: "/work".into(),
                argv: vec![],
            },
            TerminalPlacement::Window,
        )
        .unwrap();
        rt.compose(app, 120, 30);
        assert_eq!(app.mode(), Mode::Terminal);
    };
    let config = parse(plugin).unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/work".into());
    rt.compose(&mut app, 120, 30);
    shell(&mut rt, &mut app);
    run(&mut rt, &mut app, Command::Normal);
    run(&mut rt, &mut app, leader_callback(&config.keymap, 'R'));
    rt.compose(&mut app, 120, 30);
    run(&mut rt, &mut app, window_key(&config.keymap, "<prefix>1"));
    rt.compose(&mut app, 120, 30);
    let Effect::Restart {
        data: Some(data), ..
    } = run(&mut rt, &mut app, leader_callback(&config.keymap, 'U'))
    else {
        panic!("{:?}", app.notice());
    };
    assert!(
        data.contains("tab:1") && data.contains("Saved report"),
        "{data}"
    );
    let (mut app, first) = App::restore(app.saved_state());
    let config = parse(plugin).unwrap();
    let mut rt = config.runtime;
    rt.restarted(data).unwrap();
    run(&mut rt, &mut app, first);
    for _ in 0..6 {
        rt.update(&mut app, Msg::Timer);
        rt.compose(&mut app, 120, 30);
    }
    rt.lua
        .load("assert(rendered == nil and #naive.tabs.tree().root.children == 2)")
        .exec()
        .unwrap();
    shell(&mut rt, &mut app);
    let terminal = app.panel();
    rt.lua
        .load(
            r#"
        local root = naive.tabs.tree().root
        assert(#root.children == 3 and root.active == 3, "new shell must get a separate tab")
        assert(root.children[3].key == "tab:1" and rendered == nil)
    "#,
        )
        .exec()
        .unwrap();
    run(&mut rt, &mut app, window_key(&config.keymap, "<prefix>2"));
    rt.compose(&mut app, 120, 30);
    rt.lua
        .load(
            r#"
        local report = naive.tabs.tree().root.children[2]
        assert(report.key:match("^workspace:%d+:%d+$") and rendered.group == report.key)
        assert(rendered.uri == "reports://saved" and rendered.label == "Saved report")
    "#,
        )
        .exec()
        .unwrap();
    run(&mut rt, &mut app, window_key(&config.keymap, "<prefix>3"));
    rt.compose(&mut app, 120, 30);
    assert_eq!(app.panel(), terminal);
    assert_eq!(app.mode(), Mode::Terminal);
    assert_eq!(app.notice(), None);
}

#[test]
fn restart_preserves_session_owners_of_same_uri_in_one_workspace() {
    let source = r#"
        local W, R = naive.windows, naive.resources
        local uri = "reports://suite"
        reports = {}
        R.register("reports", {
          open = function()
            local owner = W.session()
            return { render = function(win)
              local name = win.state.name
              reports[name] = {resource=win.resource, opened=owner, restored=win.state.restored}
              return require("naive.ui.rows").view(win.resource, "label"):document(
                {{id="row",text={naive.ui.span(name)}}}, {key="report"})
            end }
          end,
          save = function(state) return state.name end,
          restore = function(_, name)
            return {state={name=name, restored=W.session()}}
          end,
        })
        naive.keymap.set("n", "<leader>A", function()
          home = W.current().id
          W.open(R.get_or_create {uri=uri}, {split="right", state={name="parent"}})
        end)
        naive.keymap.set("n", "<leader>B", function()
          W.open(naive.sessions.list({id=1})[1].conversation, {split="down"})
        end)
        naive.keymap.set("n", "<leader>C", function()
          assert(W.session()==1)
          W.open(R.get_or_create {uri=uri}, {split="right", state={name="child"}})
        end)
        naive.keymap.set("n", "<leader>D", function()
          W.open(R.get_or_create {uri="reports://shared", scope="client"}, {split="down", state={name="shared"}})
        end)
        naive.keymap.set("n", "<leader>H", function() W.focus(home) end)
        naive.keymap.set("n", "<leader>T", function() W.open(W.current().resource, {tab=true}) end)
        naive.keymap.set("n", "<leader>U", function() naive.restart() end)
    "#;
    let config = parse(source).unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/child".into());
    app.open("/parent".into());
    rt.compose(&mut app, 200, 48);
    for key in ['A', 'B', 'C', 'D', 'H', 'T'] {
        run(&mut rt, &mut app, leader_callback(&config.keymap, key));
        rt.compose(&mut app, 200, 48);
        assert_eq!(app.notice(), None);
    }
    rt.lua
        .load("assert(reports.parent.resource.session==2 and reports.child.resource.session==1)")
        .exec()
        .unwrap();
    let restart = |rt: &mut Runtime, app: &mut App| {
        let Effect::Restart {
            data: Some(data), ..
        } = run(rt, app, leader_callback(&config.keymap, 'U'))
        else {
            panic!("{:?}", app.notice());
        };
        assert_eq!(data.matches("reports://suite").count(), 2, "{data}");
        data
    };
    let restore = |saved, data| {
        let (mut restored, first) = App::restore(saved);
        let mut fresh = parse(source).unwrap().runtime;
        fresh.restarted(data).unwrap();
        run(&mut fresh, &mut restored, first);
        for _ in 0..6 {
            fresh.update(&mut restored, Msg::Timer);
            fresh.compose(&mut restored, 200, 48);
        }
        assert_eq!(restored.notice(), None);
        (fresh, restored)
    };
    let data = restart(&mut rt, &mut app);
    let (mut rt, mut app) = restore(app.saved_state(), data);
    rt.lua.load("assert(next(reports) == nil)").exec().unwrap();
    for deleted in [false, true] {
        let data = restart(&mut rt, &mut app);
        let mut saved = app.saved_state();
        saved.sessions.swap(0, 1);
        saved.sessions[1].deleted = deleted;
        saved.active = Some(0);
        let (mut fresh, mut restored) = restore(saved, data);
        run(
            &mut fresh,
            &mut restored,
            window_key(&config.keymap, "<prefix>1"),
        );
        fresh.compose(&mut restored, 200, 48);
        assert_eq!(restored.notice(), None);
        fresh.lua.globals().set("deleted", deleted).unwrap();
        fresh
            .lua
            .load(
                r#"
          local a, b = reports.parent, reports.child
          assert(reports.shared and not reports.shared.resource.session)
          assert(a and a.resource.session==1 and a.opened==1 and a.restored==1)
          if deleted then
            assert(not b, "missing owner was reassigned")
          else
            assert(b and b.resource~=a.resource, "session-specific views shared a resource")
            assert(b.resource.session==2 and b.opened==2 and b.restored==2)
          end
        "#,
            )
            .exec()
            .unwrap();
    }
}

#[test]
fn restart_keeps_grouped_views_and_divider_and_skips_an_unavailable_tab() {
    check_grouped_restart(false);
}

#[test]
fn restart_keeps_an_unmounted_tab_without_initial_state_across_two_restarts() {
    check_grouped_restart(true);
}

fn check_grouped_restart(twice: bool) {
    let source = r#"
        naive.display.register(function(req)
          if req.uri:match("^reports:") then return {group="reports"} end
        end)
        naive.resources.register("reports", {
          open = function(uri)
            if unavailable and uri == "reports://old" then return end
            return { render = function(win)
              if stateless and uri=="reports://one" then win.state.label="one" end
              return require("naive.ui.rows").view(win.resource,"label"):document(
                {{id="row", text={naive.ui.span(win.state.label)}}}, {key="row"})
            end }
          end,
          save = function(state) return state.label end,
          restore = function(_, label)
            if stateless and label=="one" then return {split="right"} end
            return {state={label=label}}
          end,
        })
        for key, name in pairs({A="one", B="old", C="two"}) do
          naive.keymap.set("n", "<leader>"..key, function()
            naive.windows.open(naive.resources.get_or_create{uri="reports://"..name}, {state={label=name}})
          end)
        end
        naive.keymap.set("n", "<leader>U", function() naive.restart() end)
        naive.keymap.set("n", "<leader>Y", function()
          local tree = naive.tabs.tree()
          local set = tree:group("reports")
          assert(#set.children==2 and set.active==2)
          assert(naive.windows.current().state.label=="two")
          assert(tree.root.children[1].size < 0.49, tree.root.children[1].size)
          naive.tabs.previous()
        end)
        naive.keymap.set("n", "<leader>Z", function()
          assert(naive.windows.current().state.label=="one")
          checked=true
        end)
    "#;
    let mut config = parse(source).unwrap();
    let mut app = App::default();
    app.open("/work".into());
    let rt = &mut config.runtime;
    rt.compose(&mut app, 160, 30);
    for key in ['A', 'B', 'C'] {
        run(rt, &mut app, leader_callback(&config.keymap, key));
        rt.compose(&mut app, 160, 30);
        assert_eq!(app.notice(), None);
    }
    rt.try_window_action(&mut app, naive_client::WindowAction::Resize(10))
        .unwrap();
    rt.compose(&mut app, 160, 30);
    let restarts = if twice { 2 } else { 1 };
    for _ in 0..restarts {
        let Effect::Restart {
            data: Some(data), ..
        } = run(
            &mut config.runtime,
            &mut app,
            leader_callback(&config.keymap, 'U'),
        )
        else {
            panic!("{:?}", app.notice())
        };
        let first;
        (app, first) = App::restore(app.saved_state());
        config = parse(&format!("unavailable=true\nstateless={twice}\n{source}")).unwrap();
        let rt = &mut config.runtime;
        rt.restarted(data).unwrap();
        run(rt, &mut app, first);
        for _ in 0..6 {
            rt.update(&mut app, Msg::Timer);
            rt.compose(&mut app, 160, 30);
        }
    }
    let rt = &mut config.runtime;
    for key in ['Y', 'Z'] {
        run(rt, &mut app, leader_callback(&config.keymap, key));
        rt.compose(&mut app, 160, 30);
        assert_eq!(app.notice(), None);
    }
    assert!(
        rt.lua.globals().get::<bool>("checked").unwrap(),
        "{:?}",
        app.notice()
    );
    assert_eq!(app.window_leaves().len(), 3);
}

#[test]
fn restart_restores_opted_in_views_by_uuid_and_preserves_the_callers_payload() {
    check_report_restart(false);
}

#[test]
fn restart_rebinds_a_replaced_home_window_with_its_saved_state_and_primary_document() {
    check_report_restart(true);
}

fn check_report_restart(replace_home: bool) {
    let plugin = r#"
        naive.resources.register("tests", {
          open = function(uri)
            assert(uri == "tests://suite")
            return { render = function(win)
              rendered = { uri = win.resource.uri, label = win.state.label, group = win.group,
                primary = win.primary and win.primary.key, secret = win.state.secret }
              local view=require("naive.ui.rows").view(win.resource,"tests")
              return view:document({{id="label",text={naive.ui.span(win.state.label)}}},{key="tests"})
            end }
          end,
          save = function(state) return state.label end,
          restore = function(uri, label)
            restored = label
            return { split = "right", state = { label = label } }
          end,
        })
        naive.restarted:on(function(data) payload = data end)
        naive.keymap.set("n", "<leader>T", function()
          local report = naive.resources.get_or_create { uri = "tests://suite" }
          local state = { label = "Reopened", secret = "omit-me" }
          if replace_home then
            local buffer = naive.buffers.get_or_create(report, "tests")
            naive.windows.set_resource(naive.windows.current().id, buffer, state)
          else
            naive.windows.open(report, { state = state })
          end
        end)
        naive.keymap.set("n", "<leader>U", function() naive.restart { data = "update:opaque" } end)
    "#;
    let mut config = parse(plugin).unwrap();
    config
        .runtime
        .lua
        .globals()
        .set("replace_home", replace_home)
        .unwrap();
    let mut app = App::default();
    app.open("/work".into());
    let rt = &mut config.runtime;
    rt.compose(&mut app, 120, 30);
    run(rt, &mut app, leader_callback(&config.keymap, 'T'));
    rt.compose(&mut app, 120, 30);
    let Effect::Restart {
        data: Some(data), ..
    } = run(rt, &mut app, leader_callback(&config.keymap, 'U'))
    else {
        panic!("{:?}", app.notice());
    };
    assert!(
        data.contains("Reopened") && !data.contains("omit-me"),
        "{data}"
    );
    let (mut app, first) = App::restore(app.saved_state());
    let mut rt = parse(plugin).unwrap().runtime;
    rt.restarted(data).unwrap();
    run(&mut rt, &mut app, first);
    for _ in 0..6 {
        rt.update(&mut app, Msg::Timer);
        rt.compose(&mut app, 120, 30);
    }
    assert_eq!(
        rt.lua.globals().get::<String>("payload").unwrap(),
        "update:opaque"
    );
    assert_eq!(
        rt.lua.globals().get::<String>("restored").unwrap(),
        "Reopened"
    );
    assert_eq!(
        app.window_leaves().len(),
        if replace_home { 1 } else { 2 },
        "{:?}",
        app.notice()
    );
    rt.lua
        .load(
            r#"
        assert(rendered and rendered.uri == "tests://suite", "saved report was not rendered")
        assert(rendered.label == "Reopened" and rendered.secret == nil)
    "#,
        )
        .exec()
        .unwrap();
    if replace_home {
        rt.lua
            .load(
                r#"
            assert(rendered.group == "workspace:1" and rendered.primary == "tests")
            assert(naive.tabs.tree():get(rendered.group).resource.uri == rendered.uri)
        "#,
            )
            .exec()
            .unwrap();
    }
    assert_eq!(app.notice(), None);
    assert!(app.panels.get(app.panel()).unwrap().list().is_some());
}

#[test]
fn fallback_hides_conversation_and_draft_resources() {
    let config = parse(
        r#"
        naive.ui.root(function(ctx)
          chat, draft = ctx.session.conversation, ctx.session.draft_resource
          error("bad layout")
        end)
        function visibility()
          return naive.resources.visible(chat), naive.resources.visible(draft)
        end
    "#,
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/one".into());
    let visible = rt
        .lua
        .globals()
        .get::<mlua::Function>("visibility")
        .unwrap();
    for (width, height, expected) in [
        (80, 20, (false, false)),
        (80, 4, (false, false)),
        (80, 1, (false, false)),
        (0, 20, (false, false)),
        (80, 20, (false, false)),
    ] {
        rt.compose(&mut app, width, height);
        assert!(app.notice().unwrap().contains("bad layout"));
        assert_eq!(visible.call::<(bool, bool)>(()).unwrap(), expected);
    }
    rt.cover(&mut app);
    assert_eq!(visible.call::<(bool, bool)>(()).unwrap(), (false, false));
}

#[test]
fn resources_follow_visibility_and_owner_lifetime_across_tabs_and_exit() {
    use naive_client::{TerminalPlacement, TerminalSpec};
    let config = parse(
        r#"
        naive.keymap.set("n", "<leader>T", function()
          local r = naive.resources
          local chat = naive.sessions.list()[1].conversation
          local term = naive.terminals.list()[1].resource
          assert(r.visible(chat) and not r.visible(term))
          log = {}
          for _, resource in ipairs({chat, term}) do
            for _, name in ipairs({"visible", "hidden", "dispose"}) do
              resource:on(name, function(event)
                assert(rawequal(event.resource, resource))
                table.insert(log, resource.kind .. "." .. name)
              end)
            end
          end
        end)
    "#,
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/one".into());
    let session = app.current().unwrap().id;
    rt.compose(&mut app, 120, 30);
    app.show_terminal(
        TerminalSpec {
            host: None,
            cwd: "/one".into(),
            argv: vec![],
        },
        TerminalPlacement::Reuse,
    )
    .unwrap();
    let shell = app.terminals()[0].resource;
    run(&mut rt, &mut app, leader_callback(&config.keymap, 'T'));
    rt.compose(&mut app, 120, 30);
    rt.compose(&mut app, 120, 30);
    app.terminal_exited(shell);
    rt.compose(&mut app, 120, 30);
    app.open("/two".into());
    assert!(app.delete(session));
    rt.compose(&mut app, 121, 30);
    for _ in 0..12 {
        rt.update(&mut app, Msg::Timer);
    }
    let mut events = rt.lua.globals().get::<Vec<String>>("log").unwrap();
    events.sort();
    assert_eq!(
        events,
        [
            "conversation.dispose",
            "conversation.hidden",
            "conversation.hidden",
            "conversation.visible",
            "terminal.dispose",
            "terminal.hidden",
            "terminal.visible"
        ]
    );
}

#[test]
fn cross_session_windows_keep_the_tree_and_reject_stale_draft_submissions() {
    let config = parse(
        r#"
        naive.keymap.set("n", "<leader>T", function()
          local other = naive.sessions.list()[1]
          naive.windows.open(other.conversation, { split = "right" })
        end)
    "#,
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/first".into());
    let first = app.current().unwrap().id;
    app.open("/second".into());
    let second = app.current().unwrap().id;
    rt.compose(&mut app, 140, 30);
    let home = app.panels.transcript();
    let parent_input = app.panels.prompt();
    run(&mut rt, &mut app, Command::Normal);
    run(&mut rt, &mut app, leader_callback(&config.keymap, 'T'));
    rt.compose(&mut app, 140, 30);
    let other_input = app.panels.prompt();
    assert_ne!(other_input, parent_input);
    assert!(
        app.window_leaves()
            .iter()
            .any(|leaf| leaf.id == home && leaf.visible)
    );
    assert_eq!(app.current().unwrap().id, first);
    for (session, text) in [(first, "one"), (second, "two")] {
        run(
            &mut rt,
            &mut app,
            Command::SetDraft {
                session,
                text: text.into(),
            },
        );
    }
    run(&mut rt, &mut app, Command::FocusPanel(home));
    rt.compose(&mut app, 140, 30);
    assert_eq!(app.current().unwrap().id, second);
    assert_eq!(app.panels.prompt(), parent_input);
    assert_eq!(
        run(
            &mut rt,
            &mut app,
            Command::Input(other_input, naive_client::InputAction::Submit)
        ),
        Effect::None
    );
    assert_eq!(app.sessions()[first.index()].draft, "one");
    assert_eq!(app.sessions()[second.index()].draft, "two");
    assert!(app.delete(first));
    rt.compose(&mut app, 141, 30);
    assert_eq!(app.window_leaves().len(), 1);
    assert!(app.panels.get(other_input).is_none());
    assert_eq!(app.panels.prompt(), parent_input);
}

#[test]
fn workspace_focus_distinguishes_an_unfocused_client_from_detach() {
    let mut runtime = parse(
        r#"
        changes = ""
        naive.state.watch(function()
          return not naive.workspace.attached:get() and "-" or naive.workspace.focused:get() and "F" or "U"
        end, function(value) changes = changes .. value end)
        naive.defer = function(_, run) run() end
        "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    for focus in [None, Some(true), Some(true), Some(false), Some(true), None] {
        runtime.set_focus(&mut app, focus);
    }
    assert_eq!(
        runtime.lua.globals().get::<String>("changes").unwrap(),
        "FUF-"
    );
}

#[test]
fn failed_rows_retire_the_last_selection_even_without_rebuilding_layout() {
    let config = parse(
        r#"
        local ui = naive.ui
        builds = 0
        local b=naive.buffers.get_or_create(naive.resources.create{render=function()end},"results")
        b:replace{{id="one",lines={{id="r",text="row"}}},{id="two",lines={{id="r",text="row"}}}}
        ui.root(function()
          builds = builds + 1
          return ui.document { key="results",buffer=b,decorate=function() if broken then error("row failed") end end }
        end)
        function save() naive.ui.document_action("results",function(ctx) saved=ctx.reader.id; local a,z=ctx.document:item_bounds("one") value=ctx.document:slice(a,z) end) end
        "#,
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    let id = rt.compose(&mut app, 80, 20)[0].id;
    let save = rt.lua.globals().get::<mlua::Function>("save").unwrap();
    rt.invoke(&mut app, save, false, ()).unwrap();
    rt.lua
        .load("assert(value == 'row',tostring(value))")
        .exec()
        .unwrap();
    let builds = rt.lua.globals().get::<usize>("builds").unwrap();
    rt.lua.load("broken = true").exec().unwrap();
    run(&mut rt, &mut app, Command::ScrollList(id, 1));
    rt.compose(&mut app, 80, 20);
    assert!(app.notice().unwrap().contains("row failed"));
    assert_eq!(rt.lua.globals().get::<usize>("builds").unwrap(), builds);
    rt.lua
        .load("assert(saved and not naive.ui.document_state(saved))")
        .exec()
        .unwrap();
}

#[test]
fn failed_styled_text_drops_partial_clicks_and_keeps_other_panes_interactive() {
    let mut rt = parse(
        r#"
        local ui = naive.ui
        ui.root(function()
          local function span(text)
            return { text = text, on_click = function() end }
          end
          return ui.row {
            ui.text({ { span("bad") }, { span(false) } }, { key = "bad" }),
            ui.text({ { span("good") } }, { key = "good" }),
            ui.text("focusable"),
          }
        end)
        "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    let panes = rt.compose(&mut app, 80, 20);
    let (bad, good) = (panes[0].id, panes[1].id);
    let click = Some(ItemId::Integer(0));
    assert!(rt.scene.action(good, click.as_ref()).is_some());
    assert!(rt.scene.action(bad, click.as_ref()).is_none());
}

#[test]
fn a_deferred_document_replacement_refreshes_the_same_reader() {
    let mut runtime = parse(
        r#"
        local ui = naive.ui
        local resource = naive.resources.create { render = function() end }
        local buffer = naive.buffers.get_or_create(resource, "messages")
        ui.root(function() return ui.document { key = "inbox", buffer = buffer } end)
        naive.defer(0, function()
          naive.after_action(function()
            buffer:replace { { id = "msg", lines = { { id = "title", text = "Ready" } } } }
          end)
        end)
        "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    let panel = runtime.compose(&mut app, 80, 20)[0].id;
    assert!(runtime.update(&mut app, Msg::Timer).redraw);
    let next = &runtime.compose(&mut app, 80, 20)[0];
    assert_eq!(panel, next.id);
    assert_eq!(next.document().unwrap().rows[0].line.spans[0].text, "Ready");
}

#[test]
fn document_actions_require_the_presented_revision_and_reader() {
    let mut runtime = parse(
        r#"
      local ui = naive.ui
      local resource = naive.resources.create { render = function() error("root only") end }
      local b = naive.buffers.get_or_create(resource, "decisions")
      local function item(id) return { id = id, lines = { { id = "title", text = id } } } end
      b:replace { item("d7"), item("d9") }
      stale = function() b:replace { item("d9") } end
      naive.keymap.set("n", "<CR>", function(ctx)
        assert(not ctx.window and ctx.mount == "inbox")
        naive.notify(ctx.target.item)
      end, { buffer = b, target = "item" })
      ui.root(function() return ui.document { key = "inbox", buffer = b } end)
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    let first = &runtime.compose(&mut app, 80, 20)[0];
    let panel = first.id;
    let old = first.document().unwrap().rows[0].key.clone();
    runtime.lua.load("stale()").exec().unwrap();
    run(
        &mut runtime,
        &mut app,
        Command::Activate(panel, Some(old.clone())),
    );
    assert_eq!(notification(&runtime), None);
    let next = &runtime.compose(&mut app, 70, 20)[0];
    let fresh = next.document().unwrap().rows[0].key.clone();
    run(
        &mut runtime,
        &mut app,
        Command::Activate(panel, Some(old.clone())),
    );
    run(&mut runtime, &mut app, Command::ClickItem(panel, old, 0));
    assert_eq!(notification(&runtime), None);
    run(
        &mut runtime,
        &mut app,
        Command::Activate(panel, Some(fresh)),
    );
    assert_eq!(notification(&runtime).as_deref(), Some("d9"));
}

#[test]
fn warm_document_motion_reuses_both_layouts_and_binds_the_presented_selection() {
    let config = parse(r#"
        local ui = naive.ui
        local b = naive.buffers.get_or_create(naive.resources.create {render=function() end}, "large")
        local items = {}
        for i=1,10000 do
          items[i] = {id=tostring(i), lines={{id="name",text="Result "..i},{id="status",text="Passed"}}}
        end
        b:replace(items)
        naive.keymap.set("n", "<CR>", function(ctx) naive.notify(ctx.target.item) end, { buffer=b, target="item" })
        ui.root(function() return ui.row {
          ui.document {key="a", buffer=b}, ui.document {key="b", buffer=b}
        } end)
    "#).unwrap();
    let mut runtime = config.runtime;
    use crate::document::layout::WRAPS;
    WRAPS.with_borrow_mut(|w| w.clear());
    let mut app = App::default();
    app.keymap = config.keymap;
    let panes = runtime.compose(&mut app, 100, 25);
    let (a, b) = (panes[0].id, panes[1].id);
    run(&mut runtime, &mut app, Command::FocusPanel(a));
    runtime.compose(&mut app, 100, 25);
    let start = WRAPS.with_borrow(|w| w.iter().map(|v| v.1).sum::<usize>());
    assert!(start >= 40000);
    let key = |app: &App, keys: &str| {
        let mut pending = naive_client::PendingKeys::default();
        let mut chars = keys.chars().peekable();
        while let Some(ch) = chars.next() {
            let action = pending.push_for(app, ch, |_| panic!("unexpected workspace binding"));
            if chars.peek().is_none() {
                return action.expect("complete document command");
            }
            assert!(action.is_none());
        }
        panic!("empty sequence")
    };
    let delayed = key(&app, "\r");
    for _ in 0..20 {
        let next = key(&app, "j");
        run(&mut runtime, &mut app, next);
        runtime.compose(&mut app, 100, 25);
    }
    assert_eq!(
        WRAPS.with_borrow(|w| w.iter().map(|v| v.1).sum::<usize>()),
        start
    );
    run(&mut runtime, &mut app, delayed);
    assert_eq!(notification(&runtime), None);
    let other = key(&app, "\r");
    run(&mut runtime, &mut app, Command::FocusPanel(b));
    run(&mut runtime, &mut app, other);
    assert_eq!(notification(&runtime), None);
    run(&mut runtime, &mut app, Command::FocusPanel(a));
    runtime.compose(&mut app, 100, 25);
    let fresh = key(&app, "\r");
    run(&mut runtime, &mut app, fresh);
    assert_eq!(notification(&runtime).as_deref(), Some("11"));
    let warm = std::time::Instant::now();
    for seq in ["G", "0", "w", "k", "0", "w", "v", "iw", "y", "gg"] {
        let action = key(&app, seq);
        run(&mut runtime, &mut app, action);
        runtime.compose(&mut app, 100, 25);
    }
    eprintln!(
        "warm document commands and composition: {:?}",
        warm.elapsed()
    );
    runtime
        .lua
        .load("assert(naive.registers.get().text == '10000')")
        .exec()
        .unwrap();
    assert_eq!(
        WRAPS.with_borrow(|w| w.iter().map(|v| v.1).sum::<usize>()),
        start
    );
}

fn media_viewport(keys: &str, height: u16, first: bool) -> Vec<Option<usize>> {
    let config = parse(r#"
        local ui = naive.ui
        local b = naive.buffers.get_or_create(naive.resources.create { render=function() end }, "gallery")
        local image = { id="photo", lines={{id="image",media={width_px=1,height_px=1,max_rows=6}}} }
        local title = { id="title", lines={{id="body",text="Title"}} }
        function photos(first)
          b:replace(first and {image, title} or {title, image})
        end
        ui.root(function() return ui.document { key="photos", buffer=b } end)
    "#).unwrap();
    let mut runtime = config.runtime;
    runtime
        .lua
        .globals()
        .get::<mlua::Function>("photos")
        .unwrap()
        .call::<()>(first)
        .unwrap();
    let mut app = App::default();
    app.keymap = config.keymap;
    let panel = runtime.compose(&mut app, 40, height)[0].id;
    run(&mut runtime, &mut app, Command::FocusPanel(panel));
    let mut pending = PendingKeys::default();
    for key in keys.chars() {
        runtime.compose(&mut app, 40, height);
        if let Some(cmd) = pending.push_for(&app, key, |_| panic!("unexpected workspace binding")) {
            run(&mut runtime, &mut app, cmd);
        }
    }
    runtime.compose(&mut app, 40, height)[0]
        .document()
        .unwrap()
        .rows
        .iter()
        .map(|row| row.geometry.row_index)
        .collect()
}

#[test]
fn media_logical_jumps_reset_the_strip() {
    let last = "j";
    assert_eq!(media_viewport(last, 4, true), [3, 4, 5, 6].map(Some));
    let jumps = ["gg", "1G"].map(|jump| media_viewport(&format!("{last}{jump}"), 4, true));
    assert_eq!(jumps, [[1, 2, 3, 4].map(Some); 2]);
}

#[test]
fn media_logical_moves_reveal_the_block_within_the_viewport() {
    for key in ["j", "gj", "G"] {
        for height in [4, 6] {
            assert_eq!(
                media_viewport(key, height, false),
                (1..=usize::from(height)).map(Some).collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn row_motions_cross_media_that_fits_and_page_through_taller_blocks() {
    let config = parse(r#"
        local ui = naive.ui
        local b = naive.buffers.get_or_create(naive.resources.create { render=function() end }, "gallery")
        b:replace {
          { id="title", lines={{id="body",text="Title"}} },
          { id="image", lines={{id="photo",media={width_px=1,height_px=1,max_rows=10,alt="ALT"}}} },
          { id="caption", lines={{id="body",text=("x"):rep(60)}} },
          { id="after", lines={{id="body",text="After"}} },
        }
        naive.keymap.set({"n","x"}, "X", function(ctx)
          local c, a = ctx.cursor, ctx.anchor
          snapshot = table.concat({c.item, c.byte, a and a.item or "-"}, "/")
        end, {buffer=b})
        ui.root(function() return ui.document { key="photos", buffer=b } end)
    "#).unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    app.keymap = config.keymap;
    let panel = runtime.compose(&mut app, 40, 12)[0].id;
    run(&mut runtime, &mut app, Command::FocusPanel(panel));
    let mut check = |height, keys: &str, expected: &str| {
        runtime.compose(&mut app, 40, height);
        let mut pending = PendingKeys::default();
        for key in keys.chars() {
            if let Some(cmd) = pending.push_for(&app, key, |_| panic!("unexpected binding")) {
                run(&mut runtime, &mut app, cmd);
                runtime.compose(&mut app, 40, height);
            }
        }
        if let Some(name) = keys.strip_suffix('y') {
            let copied: String = runtime
                .lua
                .load("naive.registers.get().text")
                .eval()
                .unwrap();
            assert_eq!(copied, expected, "{name}");
        } else {
            let mut at: String = runtime.lua.globals().get("snapshot").unwrap();
            if at.starts_with("image/") {
                let rows = runtime.compose(&mut app, 40, height)[0].document();
                let strips = rows.as_ref().unwrap().rows.iter();
                let shown: Vec<_> = strips.filter_map(|r| r.geometry.row_index).collect();
                at = format!("image/{}..{}", shown[0], shown[shown.len() - 1]);
            }
            assert_eq!(at, expected, "{keys} at {height}");
        }
    };
    for height in [10, 12] {
        check(height, "ggjX", "image/1..10");
        check(height, "jX", "caption/0/-");
        check(height, "jX", "caption/40/-");
        check(height, "kkX", "image/1..10");
        check(height, "kX", "title/0/-");
        check(height, "2jX", "caption/0/-");
        check(height, "gjX", "after/0/-");
        check(height, "3kX", "image/1..10");
        check(height, "99jX", "after/0/-");
        check(height, "99kX", "title/0/-");
        check(height, "vjjX", "caption/0/title");
        check(height, "y", "Title\nALT\nx");
    }
    check(4, "ggjX", "image/1..4");
    check(4, "jX", "image/5..8");
    check(4, "jX", "image/7..10");
    check(4, "jX", "caption/0/-");
    check(4, "kX", "image/8..10");
    check(4, "3kX", "title/0/-");
    check(4, "4jX", "caption/0/-");
    check(4, "gkX", "image/1..4");
    check(4, "gjX", "caption/0/-");
}

#[test]
fn media_column_limit_matches_thumbnail_strips() {
    let mut runtime = parse(r#"
        local ui = naive.ui
        local b = naive.buffers.get_or_create(naive.resources.create { render=function() end }, "gallery")
        local photo = {width=1600,height=300,columns=2,rows=1,rgba="/wAA/wAA//8="}
        b:replace { { id="photo", lines={{id="image",
          media={width_px=1600,height_px=300,max_columns=48,max_rows=10}}} } }
        ui.root(function()
          return ui.document {key="gallery",buffer=b,decorate=function(pos,width,cell)
            return ui.image_rows(photo,math.min(width,48),10,cell)[pos.row_index]
          end}
        end)
    "#).unwrap().runtime;
    runtime.set_cell(Some((10, 20)));
    let mut app = App::default();
    for (width, height) in [(120, 5), (32, 3)] {
        let panes = runtime.compose(&mut app, width, 12);
        let rows = &panes[0].document().unwrap().rows;
        assert_eq!(rows.len(), height);
        for (i, row) in rows.iter().enumerate() {
            let strip = &row.line.graphics[0].1;
            assert_eq!((strip.index as usize, strip.count as usize), (i, height));
        }
    }
}

#[test]
fn document_cell_changes_remeasure_media_without_rewrapping_text() {
    use crate::document::layout::WRAPS;
    let mut runtime = parse(include_str!(
        "../../../../../runtime/tests/document_media.lua"
    ))
    .unwrap()
    .runtime;
    WRAPS.with_borrow_mut(|w| w.clear());
    let mut app = App::default();
    let mut rows = |cell, counts: [usize; 2], measures| {
        runtime.set_cell(cell);
        let panes = runtime.compose(&mut app, 72, 20);
        assert_eq!(panes.len(), 2);
        let mut hits = vec![];
        let mut expected = vec![];
        for ((pane, count), key) in panes.iter().zip(counts).zip(["a", "b"]) {
            let rows = &pane.document().unwrap().rows;
            assert_eq!(rows.len(), count + 2);
            for (i, row) in rows[1..=count].iter().enumerate() {
                let g = &row.geometry;
                assert_eq!(
                    (&*g.item, &*g.line, g.byte, g.row_index),
                    ("image", "photo", 0, Some(i + 1))
                );
                assert!(g.cells.is_empty());
                let [(0, strip)] = row.line.graphics.as_slice() else {
                    panic!("missing strip")
                };
                assert_eq!(
                    (strip.cell, strip.index as usize, strip.count as usize),
                    (cell.unwrap_or((1, 2)), i, count)
                );
                hits.push(Command::ClickItem(pane.id, row.key.clone(), 5));
                expected.push(format!("{key}/image/photo/0"));
            }
            let after = &rows[count + 1];
            assert!(after.line.graphics.is_empty() && after.geometry.row_index.is_none());
            hits.push(Command::ClickItem(pane.id, after.key.clone(), 0));
            expected.push(format!("{key}/after/caption/0"));
        }
        for action in hits {
            run(&mut runtime, &mut app, action);
            runtime.compose(&mut app, 72, 20);
        }
        assert_eq!(
            runtime.lua.globals().get::<Vec<String>>("clicks").unwrap(),
            expected
        );
        runtime.lua.load("clicks = {}").exec().unwrap();
        WRAPS.with_borrow(|w| {
            assert_eq!(w.iter().map(|v| v.2).sum::<usize>(), 4);
            assert_eq!(w.iter().filter(|v| &*v.0 == "image").count(), measures);
        });
    };
    rows(None, [10, 8], 2);
    rows(Some((9, 18)), [10, 8], 4);
    rows(Some((9, 18)), [10, 8], 4);
    rows(Some((10, 18)), [10, 9], 6);
    rows(Some((10, 24)), [8, 7], 8);
    rows(None, [10, 8], 10);
}

#[test]
fn cell_reflow_keeps_each_readers_folds_selection_and_scroll_anchor() {
    let config = parse(r#"
        local ui = naive.ui
        local b = naive.buffers.get_or_create(naive.resources.create {render=function() end}, "report")
        local image = {id="chart",parent="section",lines={{id="plot",
          media={width_px=2,height_px=1,max_rows=10,alt="Café 界"}}}}
        local items = {{id="section",lines={{id="header",text="Chart"}}},image}
        for i=1,15 do
          items[#items+1]={id=tostring(i),lines={{id="body",text="Text 界 sample "..i}}}
        end
        b:replace(items)
        local revision = b.revision
        naive.keymap.set({"n","x"}, "X", function(ctx)
          assert(b.revision == revision)
          local a,c = ctx.anchor,ctx.cursor
          snapshot = table.concat({ctx.mount,tostring(ctx.reader:folded("section")),
            ctx.top.item,c.item,c.line,c.byte,a and a.byte or "-"}, "/")
        end,{buffer=b})
        ui.root(function()
          return ui.row {ui.document {key="a",buffer=b},ui.document {key="b",buffer=b}}
        end)
    "#).unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    app.keymap = config.keymap;
    use crate::document::layout::WRAPS;
    WRAPS.with_borrow_mut(|w| w.clear());
    runtime.set_cell(Some((9, 18)));
    let panes = runtime.compose(&mut app, 80, 8);
    let (a, b) = (panes[0].id, panes[1].id);
    let lua = runtime.lua.clone();
    let mut check = |panel, cell, keys: &str, expected| {
        runtime.set_cell(cell);
        runtime.compose(&mut app, 80, 8);
        run(&mut runtime, &mut app, Command::FocusPanel(panel));
        runtime.compose(&mut app, 80, 8);
        let mut pending = PendingKeys::default();
        for key in keys.chars() {
            if let Some(command) = pending.push_for(&app, key, |_| panic!("unexpected binding")) {
                run(&mut runtime, &mut app, command);
                runtime.compose(&mut app, 80, 8);
            }
        }
        assert_eq!(
            runtime.lua.globals().get::<String>("snapshot").unwrap(),
            expected
        );
    };
    check(b, Some((9, 18)), "zaX", "b/true/section/section/header/0/-");
    check(a, Some((9, 18)), "G0wwviwX", "a/false/8/15/body/14/9");
    check(a, Some((10, 24)), "X", "a/false/8/15/body/14/9");
    check(a, None, "Xy", "a/false/8/15/body/14/9");
    lua.load("assert(naive.registers.get().text == 'sample')")
        .exec()
        .unwrap();
    check(a, None, "ggjX", "a/false/chart/chart/plot/0/-");
    check(a, None, "yygjX", "a/false/chart/1/body/0/-");
    lua.load("assert(naive.registers.get().text == 'Café 界')")
        .exec()
        .unwrap();
    check(a, None, "gkX", "a/false/chart/chart/plot/0/-");
    check(a, Some((10, 24)), "X", "a/false/chart/chart/plot/0/-");
    check(a, Some((10, 24)), "gjX", "a/false/chart/1/body/0/-");
    check(a, Some((10, 24)), "gkvyX", "a/false/chart/chart/plot/0/-");
    check(b, Some((10, 24)), "X", "b/true/section/section/header/0/-");
    WRAPS.with_borrow(|w| assert_eq!(w.iter().filter(|v| &*v.0 == "chart").count(), 5));
    runtime
        .lua
        .load("assert(naive.registers.get().text == 'Café 界')")
        .exec()
        .unwrap();
}

#[test]
fn a_later_strip_moves_to_the_last_one_when_its_image_shrinks() {
    let config = parse(r#"
        local ui = naive.ui
        local b = naive.buffers.get_or_create(naive.resources.create {render=function() end}, "report")
        local items = {
          {id="header",lines={{id="t",text="Chart"}}},
          {id="chart",lines={{id="plot",media={width_px=2,height_px=1,max_rows=10}}}},
        }
        for i=1,15 do items[#items+1]={id=tostring(i),lines={{id="body",text="Text "..i}}} end
        b:replace(items)
        ui.root(function() return ui.document {key="a",width=40,buffer=b} end)
    "#).unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    app.keymap = config.keymap;
    let panel = runtime.compose(&mut app, 40, 8)[0].id;
    run(&mut runtime, &mut app, Command::FocusPanel(panel));
    let mut reader = |cell, keys: &str| {
        runtime.set_cell(cell);
        let mut panes = runtime.compose(&mut app, 40, 8);
        let mut pending = PendingKeys::default();
        for key in keys.chars() {
            if let Some(command) = pending.push_for(&app, key, |_| panic!("unexpected binding")) {
                run(&mut runtime, &mut app, command);
                panes = runtime.compose(&mut app, 40, 8);
            }
        }
        let cursor = app.panels.get(panel).unwrap().list().unwrap();
        let cursor = cursor.cursor.clone().unwrap();
        let rows = &panes[0].document().unwrap().rows;
        let at = rows.iter().find(|r| r.key == cursor).unwrap();
        let shown: Vec<_> = rows
            .iter()
            .map(|r| (r.geometry.item.to_string(), r.geometry.row_index))
            .collect();
        (at.geometry.row_index, shown)
    };
    let strips = |from, to, texts: usize| {
        (from..=to)
            .map(|i| ("chart".into(), Some(i)))
            .chain((1..=texts).map(|i| (i.to_string(), None)))
            .collect::<Vec<(String, Option<usize>)>>()
    };
    assert_eq!(reader(None, "ggj"), (Some(1), strips(1, 8, 0)));
    assert_eq!(reader(None, "j"), (Some(9), strips(3, 10, 0)));
    assert_eq!(reader(Some((10, 24)), ""), (Some(8), strips(3, 8, 2)));
    assert_eq!(reader(None, ""), (Some(8), strips(3, 10, 0)));
}

#[test]
fn render_rejects_effects_even_through_saved_functions_and_recovers() {
    for effect in [
        "timer(0, print)",
        "redraw()",
        "subscribe(naive.sessions.events.created, print)",
        "naive.sessions.before_submit:add(print)",
        "naive.scope('broken'):on(naive.sessions.events.created, print)",
        "stat('/tmp')",
        "io.open('/tmp')",
        "naive.sessions.before_enter:add(print)",
        "naive.ui.loader(print)",
        "naive.cancel_timer(print)",
        "naive.system({'echo'})",
        "naive.host.system({'echo'})",
        "naive.host.read('/tmp')",
        "naive.bridge.emit('broken')",
        "naive.bridge.on('broken', print)",
        "naive.bridge.call('broken')",
        "naive.net.connect({host = 'localhost', port = 4}, {})",
    ] {
        let mut config = parse(&format!(r#"
            local timer, redraw, subscribe, stat = naive.defer, naive.ui.redraw, naive.sessions.events.created.on, naive.fs.stat
            local function effect() {effect} end
            require("naive.defaults").setup {{ sidebar = function() effect() end }}
            naive.keymap.set("n", "<leader>b", function()
                redraw()
                timer(0, print)
                require("naive.defaults").setup()
            end)
        "#)).unwrap();
        let mut app = App::default();
        app.open("/project".into());
        let rt = &mut config.runtime;
        rt.compose(&mut app, 100, 12);
        assert!(
            app.notice().unwrap_or_default().contains("during render"),
            "{effect}: {:?}",
            app.notice()
        );
        run(rt, &mut app, leader_callback(&config.keymap, 'b'));
        assert_eq!(rt.compose(&mut app, 100, 12).len(), 10);
    }
}

#[test]
fn loaders_publish_only_successful_render_requests_and_coalesce_before_dispatch() {
    let mut config = parse(
        r#"
        local seen = {}
        local request = naive.ui.loader(function(key, value)
            table.insert(seen, key .. value)
        end, 1)
        local function cancelled() table.insert(seen, "cancelled") end
        naive.defer(0, cancelled)
        naive.cancel_timer(cancelled)
        local root = naive.ui.root()
        naive.ui.root(function(ctx)
            request("item", ctx.width)
            request("overflow", ctx.width)
            if ctx.width == 102 then error("failed frame") end
            return root(ctx)
        end)
        naive.keymap.set("n", "<leader>b", function()
            naive.notify(table.concat(seen, ","))
        end)
    "#,
    )
    .unwrap();
    let mut app = App::default();
    app.open("/project".into());
    let rt = &mut config.runtime;
    for width in 100..103 {
        rt.compose(&mut app, width, 12);
    }
    assert!(app.notice().unwrap_or_default().contains("failed frame"));
    rt.update(&mut app, Msg::Timer);
    run(rt, &mut app, leader_callback(&config.keymap, 'b'));
    assert_eq!(notification(rt).as_deref(), Some("item101"));
}

#[test]
fn document_stream_keeps_untouched_items_and_both_readers() {
    use crate::document::layout::WRAPS;
    let config = parse(include_str!(
        "../../../../../runtime/tests/document_stream.lua"
    ))
    .unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    app.keymap = config.keymap;
    WRAPS.with_borrow_mut(|w| w.clear());
    let panes = runtime.compose(&mut app, 123, 20);
    assert_eq!((panes[0].bounds.width, panes[1].bounds.width), (80, 43));
    let b = panes[1].id;
    run(&mut runtime, &mut app, Command::FocusPanel(b));
    runtime.compose(&mut app, 123, 20);
    let mut pending = PendingKeys::default();
    let mut samples = vec![];
    let renders = runtime.lua.globals().get::<usize>("renders").unwrap();
    for ch in "lvll"
        .chars()
        .chain(std::iter::repeat_n('Z', 51))
        .chain(['X'])
    {
        let command = pending
            .push_for(&app, ch, |_| panic!("unexpected workspace binding"))
            .unwrap();
        if ch == 'Z' && samples.is_empty() {
            assert_eq!(
                runtime.lua.globals().get::<usize>("renders").unwrap(),
                renders
            );
            WRAPS.with_borrow_mut(|w| {
                assert_eq!(w.len(), 8000);
                w.clear()
            });
        }
        let now = std::time::Instant::now();
        run(&mut runtime, &mut app, command);
        let panes = runtime.compose(&mut app, 123, 20);
        let elapsed = now.elapsed();
        let a = panes[0].document().unwrap();
        let last = a.rows.last().unwrap();
        assert_eq!(last.geometry.generation, a.generation);

        assert_eq!(&*last.geometry.item, "4000");
        assert_eq!(&*last.geometry.line, "5");
        assert_eq!(a.selected.as_ref(), Some(&last.key));
        if ch == 'Z' {
            let n = samples.len();
            assert_eq!(last.geometry.revision, n as u64 + 2);
            let read = panes[1].document().unwrap();
            assert!(
                read.rows
                    .iter()
                    .any(|r| r.selection.is_some() && &*r.geometry.item == "2000")
            );
            WRAPS.with_borrow_mut(|w| {
                if n < 50 {
                    assert_eq!(w.len(), 2);
                    assert!(w.iter().all(|v| &*v.0 == "4000"));
                    samples.push(elapsed);
                } else {
                    assert_eq!(w.len(), 100);
                    assert!(w.iter().all(|v| v.0.starts_with('-')));
                    eprintln!("prepend: {elapsed:?}");
                }
                w.clear()
            });
        }
    }
    assert!(runtime.lua.globals().get::<bool>("verified").unwrap());
    samples.sort();
    eprintln!(
        "50 updates: p50 {:?} p95 {:?}, 0 untouched wraps",
        samples[24], samples[47]
    );
}

#[test]
fn document_patch_is_atomic_and_moves_reuse_layout() {
    use crate::document::layout::WRAPS;
    let config=parse(r#"
        local ui=naive.ui
        local b=naive.buffers.get_or_create(naive.resources.create{render=function()end},"log")
        local function item(id,text)
            return {id=id,lines={{id="body",text=text or id,prefix=ui.span("> ")}}}
        end
        local function initial() return {item("a"),item("b"),item("c")} end
        b:replace(initial())
        naive.keymap.set("n","X",function(ctx)
            assert(ctx.reader:follow())
            assert(not ctx.reader:follow(false))
        end,{buffer=b})
        naive.keymap.set("n","R",function(ctx)
            assert(not ctx.reader:follow())
            b:replace(initial())
        end,{buffer=b})
        naive.keymap.set("n","Z",function(ctx)
            assert(not ctx.reader:follow())
            local base=b.revision
            assert(not b:patch(base-1,{removed={"c"}}))
            assert(not pcall(b.patch,b,base,{updated={item("c","mutated")},moved={{id="b",index=8}}}))
            assert(b:patch(base,{
                updated={item("a","a\t界é")},
                removed={"b"},moved={{id="c",index=1}},inserted={{item=item("d")}}
            })==base+1)
        end,{buffer=b})
        naive.keymap.set("n","F",function(ctx) assert(ctx.reader:follow(true)) end,{buffer=b})
        ui.root(function() return ui.document{key="log",buffer=b,follow=true} end)
    "#).unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    app.keymap = config.keymap;
    let panel = runtime.compose(&mut app, 80, 8)[0].id;
    run(&mut runtime, &mut app, Command::FocusPanel(panel));
    runtime.compose(&mut app, 80, 8);
    WRAPS.with_borrow_mut(|w| w.clear());
    let mut pending = PendingKeys::default();
    for ch in ['X', 'R', 'Z', 'F'] {
        let command = pending
            .push_for(&app, ch, |_| panic!("expected mapping"))
            .unwrap();
        run(&mut runtime, &mut app, command);
        let view = runtime.compose(&mut app, 80, 8)[0].document().unwrap();
        if matches!(ch, 'X' | 'R') {
            WRAPS.with_borrow(|w| assert!(w.is_empty()));
            continue;
        }
        let rows = &view.rows;
        assert_eq!(
            rows.iter().map(|r| &*r.geometry.item).collect::<Vec<_>>(),
            ["c", "a", "d"]
        );
        assert_eq!(rows[0].line.spans[1].text, "c");
        assert_eq!(
            &*rows[1].geometry.cells,
            &[(2..3, 0..1), (3..6, 1..2), (6..8, 2..5), (8..9, 5..8)]
        );
        assert_eq!(
            view.selected.as_ref(),
            Some(&rows[if ch == 'F' { 2 } else { 0 }].key)
        );
        WRAPS.with_borrow(|w| assert_eq!(w.iter().map(|v| &*v.0).collect::<Vec<_>>(), ["a", "d"]));
    }
}

#[test]
fn document_callbacks_refresh_sibling_text_after_handling_selecting_and_operating() {
    let config=parse(r#"
        local ui = naive.ui
        local b = naive.buffers.get_or_create(naive.resources.create { render = function() end }, "report")
        b:replace { { id = "item", lines = { { id = "line", text = "one two" } } } }
        local status = "initial"
        ui.root(function()
          return ui.column {
            ui.text({status}, { height = 1 }),
            ui.document { key = "body", buffer = b },
          }
        end)
        naive.keymap.set("n", "H", function(ctx)
          status = "handled"
          return ctx:handled()
        end, { buffer = b })
        naive.keymap.set("n", "Q", function(ctx)
          return ctx:operator(function(value) status = "operator " .. value.text end)
        end, { buffer = b })
        naive.keymap.set("n", "S", function(ctx)
          status = "selected"
          local last = ctx.document:advance_bytes(ctx.cursor, 3)
          ctx.reader:select(ctx:range(ctx.cursor, last, "character", "exclusive"))
        end, { buffer = b })
    "#).unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    app.keymap = config.keymap;
    let panel = runtime
        .compose(&mut app, 80, 10)
        .iter()
        .find(|p| p.document().is_some())
        .unwrap()
        .id;
    run(&mut runtime, &mut app, Command::FocusPanel(panel));
    runtime.compose(&mut app, 80, 10);
    let mut pending = PendingKeys::default();
    let mut labels = Vec::new();
    for keys in ["H", "Qiw", "S"] {
        for ch in keys.chars() {
            if let Some(cmd) = pending.push_for(&app, ch, |_| panic!("expected document mapping")) {
                run(&mut runtime, &mut app, cmd);
                runtime.compose(&mut app, 80, 10);
            }
        }
        let panes = runtime.compose(&mut app, 80, 10);
        labels.push(
            panes.iter().find_map(|p| p.text()).unwrap().lines[0].spans[0]
                .text
                .clone(),
        );
    }
    assert_eq!(labels, ["handled", "operator one", "selected"]);
    assert_eq!(
        runtime
            .compose(&mut app, 80, 10)
            .iter()
            .find_map(|p| p.document())
            .unwrap()
            .rows[0]
            .selection,
        Some(0..3)
    );
}

#[test]
fn document_row_tracks_wrapping_and_viewport_bounds() {
    let config = parse(r#"
        local ui = naive.ui
        local b = naive.buffers.get_or_create(naive.resources.create { render = function() end }, "report")
        b:replace {
          { id = "title", lines = { { id = "text", text = string.rep("x", 48) } } },
          { id = "reply", lines = { { id = "line", text = "" } } },
        }
        ui.root(function()
          return ui.row {
            ui.text("left", { width = 8 }),
            ui.column {
              ui.text("head", { height = 1 }),
              ui.document { key = "body", buffer = b },
            },
          }
        end)
    "#).unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    for (width, rows) in [(80, 1), (40, 2)] {
        let bounds = runtime
            .compose(&mut app, width, 10)
            .iter()
            .find(|p| p.document().is_some())
            .unwrap()
            .bounds;
        let row: (u16, u16, u16) = runtime
            .lua
            .load(
                r#"
            local row = naive.ui.document_row("body", "reply")
            return row.x, row.y, row.width
        "#,
            )
            .eval()
            .unwrap();
        assert_eq!(row, (bounds.x, bounds.y + rows, bounds.width));
    }
    runtime.compose(&mut app, 40, 3);
    runtime
        .lua
        .load(
            r#"
        assert(naive.ui.document_row("body", "title"))
        assert(not naive.ui.document_row("body", "reply"))
        assert(not naive.ui.document_row("body", "missing"))
    "#,
        )
        .exec()
        .unwrap();
}

#[test]
fn document_decorations_measure_the_final_display_row_and_keep_source_positions() {
    let config = parse(r#"
        local ui = naive.ui
        local b = naive.buffers.get_or_create(naive.resources.create {render=function() end}, "results")
        b:replace({
          {id="a", lines={{id="text",text="abcdefghij"}}},
          {id="b", lines={{id="text",text="123456"}}},
          {id="c", lines={{id="text",spans={{text="long",display="界"}}}},
           virt_lines={above={{ui.span("above")}},below={{ui.span("below")}}}},
          {id="d", lines={{id="text",spans={{text="long",display="界"}}}}},
        })
        ui.root(function()
          return ui.document{key="view",buffer=b,decorate=function(row)
            return { suffix=ui.span("+"), fill=ui.span("."), right={ui.span("界"),ui.span("!")} }
          end}
        end)
    "#).unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    let view = runtime.compose(&mut app, 8, 12)[0].document().unwrap();
    let text = view
        .rows
        .iter()
        .map(|row| {
            row.line
                .spans
                .iter()
                .map(|s| s.text.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        text,
        [
            "abcdefgh",
            "ij+..界!",
            "123456+.",
            "above",
            "界",
            "below+..",
            "界+..界!"
        ]
    );
    assert_eq!(view.rows[1].geometry.byte, 8);
    assert_eq!(view.rows[1].geometry.cells.len(), 2);
    assert_eq!(view.rows[6].geometry.cells[0], (0..2, 0..4));
}

#[test]
fn document_decoration_layers_compose_additively_report_virtual_rows_and_halt_errors_per_frame() {
    let config = parse(r#"
        local ui = naive.ui
        local b = naive.buffers.get_or_create(naive.resources.create {render=function() end}, "layers")
        local px = ui.image_rows({ width = 2, height = 1, columns = 2, rows = 1, rgba = "/wAA/wAA//8=" }, 2, 1)[1].pixels
        b:replace({
          {
            id = "a",
            padding_top = 1,
            padding_bottom = 1,
            virt_lines = { above = { { ui.span("up") } }, below = { { ui.span("dn") } } },
            lines = { { id = "t", text = "hi" } },
          },
          { id = "b", lines = { { id = "t", text = "ok" } } },
        })
        seen = {}
        broken_calls = 0
        b:decorate("alpha", function(row)
          seen[#seen + 1] = (row.padding or row.virtual or "line")
          if row.item == "b" then
            return {
              suffix = ui.span("+"),
              right = ui.span("a"),
              fill = ui.span("."),
              background = "panel",
              graphics = { { column = 1, pixels = px } },
              redraw_after = 200,
            }
          end
        end)
        b:decorate("beta", function(row)
          if row.item == "b" then
            return {
              suffix = ui.span("!"),
              right = ui.span("b"),
              fill = ui.span("-"),
              background = "accent",
              graphics = { { column = 4, pixels = px } },
              redraw_after = 50,
            }
          end
        end, { priority = 10 })
        b:decorate("broken", function()
          broken_calls = broken_calls + 1
          return { suffix = ui.span("bad"), fill = ui.span("wide") }
        end, { priority = 20 })
        ui.root(function()
          return ui.document {
            key = "view",
            buffer = b,
            decorate = function(row)
              if row.item == "b" then
                return {
                  suffix = ui.span(":"),
                  right = ui.span("m"),
                  graphics = { { column = 0, pixels = px } },
                  redraw_after = 120,
                }
              end
            end,
          }
        end)
    "#).unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    let view = runtime.compose(&mut app, 12, 10)[0].document().unwrap();
    let delay = view.redraw_after.unwrap();
    assert!(delay <= std::time::Duration::from_millis(50), "{delay:?}");
    let last = &view.rows[5];
    let text: String = last.line.spans.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(text, "ok:+!----mab");
    assert_eq!(last.line.background.as_deref(), Some("accent"));
    let columns: Vec<u16> = last.line.graphics.iter().map(|(c, _)| *c).collect();
    assert_eq!(columns, vec![0, 1, 4]);
    let seen: Vec<String> = runtime.lua.globals().get("seen").unwrap();
    assert_eq!(
        seen,
        vec!["top", "above", "line", "below", "bottom", "line"]
    );
    let broken_calls: usize = runtime.lua.globals().get("broken_calls").unwrap();
    assert_eq!(broken_calls, 1);
}

#[test]
fn document_gutters_follow_wraps_and_padding_without_moving_source() {
    let config = parse(r#"
        local ui = naive.ui
        local b = naive.buffers.get_or_create(naive.resources.create {render=function() end}, "edges")
        b:replace({
          {id="a", folded=true, padding_top=1, padding_bottom=1, lines={{id="line",text=string.rep("x", 44)}}},
          {id="b", parent="a", lines={{id="line",text="hidden"}}}
        })
        ui.root(function()
          return ui.document{
            key="edges", buffer=b,
            prepare=function(widths) assert(widths[1]==36) end,
            gutters={
              {side="left", width=1, render=function(pos, size, width)
                assert(pos.folded and size==1 and width==36)
                assert(pos.first==(pos.padding=="top") and pos.last==(pos.padding=="bottom"))
                return ui.span(pos.padding or (pos.wrapped and "+" or "|"))
              end},
              {side="right", width=1, render=function() return ui.span("!") end},
              {side="left", width=2, render=function() return {ui.span("1"),ui.span(" ")} end},
            },
          }
        end)
    "#).unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    let view = runtime.compose(&mut app, 40, 8)[0].document().unwrap();
    assert_eq!((view.left_inset, view.right_inset), (3, 1));
    let rows = &view.rows;
    assert_eq!(rows.len(), 4);
    assert_eq!(
        rows.iter()
            .map(|r| r.gutters[0].spans[0].text.as_str())
            .collect::<Vec<_>>(),
        ["top", "|", "+", "bottom"]
    );
    assert_eq!(rows[2].gutters[1].column, 39);
    assert_eq!(rows[2].gutters[2].column, 1);
    assert_eq!(rows[2].gutters[2].spans[1].text, " ");
    assert_eq!(rows[1].geometry.cells[0], (0..1, 0..1));
    assert_eq!(rows[2].geometry.cells[0].0, 0..1);
    assert_eq!(rows[2].geometry.byte, 36);
}

#[test]
fn narrow_gutters_keep_a_source_cell_and_skip_columns_that_do_not_fit() {
    let config = parse(r#"
        local ui = naive.ui
        local b = naive.buffers.get_or_create(naive.resources.create {render=function() end}, "columns")
        b:replace({{id="a",gap=1,lines={{id="line",text="xy"}}}})
        ui.root(function()
          return ui.document{
            key="columns",buffer=b,margin=1,
            gutters={
              {side="right",width=8,render=function(pos,size,width)
                assert(size==2 and width==1)
                if pos.first then return ui.span("!") end
              end},
              {side="left", width=2, render=function() error("invisible column") end},
            },
            decorate=function(pos,width)
              assert(width==1 and pos.last==pos.wrapped and not pos.folded)
              return {extend=10}
            end,
          }
        end)
    "#).unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    let view = runtime.compose(&mut app, 5, 6)[0].document().unwrap();
    assert_eq!((view.left_inset, view.right_inset), (1, 3));
    assert_eq!(view.rows.len(), 3);
    assert!(view.rows[0].gutters.is_empty());
    assert_eq!(view.rows[1].gutters[0].column, 2);
    assert_eq!(view.rows[1].gutters[0].width, 2);
    assert!(view.rows[2].gutters.is_empty());
    assert_eq!(view.rows[2].geometry.byte, 1);
}

#[test]
fn document_wheel_only_pauses_follow_when_the_viewport_moves() {
    let config=parse(r#"
        local ui = naive.ui
        local b = naive.buffers.get_or_create(naive.resources.create { render = function() end }, "tail")
        local function item(i) return { id = tostring(i), lines = { { id = "line", text = tostring(i) } } } end
        local items = {}
        for i = 1, 20 do items[i] = item(i) end
        b:replace(items)
        ui.root(function() return ui.document { key = "tail", buffer = b, follow = true } end)
        naive.keymap.set("n", "X", function(ctx)
          following = ctx.reader:follow()
          b:patch(b.revision, { inserted = { { item = item(20 + b.revision) } } })
        end, { buffer = b })
    "#).unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    app.keymap = config.keymap;
    let panel = runtime.compose(&mut app, 80, 8)[0].id;
    run(&mut runtime, &mut app, Command::FocusPanel(panel));
    runtime.compose(&mut app, 80, 8);
    for (wheel, following, last) in [(3, true, "21"), (-3, false, "18")] {
        run(&mut runtime, &mut app, Command::ScrollList(panel, wheel));
        runtime.compose(&mut app, 80, 8);
        let cmd = PendingKeys::default()
            .push_for(&app, 'X', |_| panic!())
            .unwrap();
        run(&mut runtime, &mut app, cmd);
        let view = runtime.compose(&mut app, 80, 8)[0].document().unwrap();
        let tail = view.rows.last().unwrap();
        assert_eq!(&*tail.geometry.item, last);
        assert_eq!(view.selected.as_ref(), Some(&tail.key));
        assert_eq!(
            runtime.lua.globals().get::<bool>("following").unwrap(),
            following
        );
    }
}

#[test]
fn document_move_to_end_reports_the_last_grapheme() {
    let config=parse(r#"
        local b = naive.buffers.get_or_create(naive.resources.create { render = function() end }, "report")
        b:replace { { id = "item", lines = { { id = "line", text = "c" } } } }
        naive.ui.root(function() return naive.ui.document { key = "body", buffer = b } end)
        naive.keymap.set("n", "M", function(ctx)
          local first, last = ctx.document:item_bounds("item")
          assert(last.byte == 1 and ctx.document:slice(first, last) == "c")
          ctx.reader:move(last)
          moved = true
        end, { buffer = b })
        naive.keymap.set("n", "X", function(ctx) byte = ctx.cursor.byte end, { buffer = b })
    "#).unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    app.keymap = config.keymap;
    let panel = runtime.compose(&mut app, 80, 8)[0].id;
    run(&mut runtime, &mut app, Command::FocusPanel(panel));
    runtime.compose(&mut app, 80, 8);
    for ch in ['M', 'X'] {
        let cmd = PendingKeys::default()
            .push_for(&app, ch, |_| panic!())
            .unwrap();
        run(&mut runtime, &mut app, cmd);
        runtime.compose(&mut app, 80, 8);
    }
    assert!(runtime.lua.globals().get::<bool>("moved").unwrap());
    assert_eq!(runtime.lua.globals().get::<usize>("byte").unwrap(), 0);
}

#[test]
fn document_patch_rejects_invalid_arrays_without_publishing() {
    parse(r#"
        local b = naive.buffers.get_or_create(naive.resources.create { render = function() end }, "log")
        local item = { id = "item", lines = { { id = "line", text = "c" } } }
        b:replace { item }
        for _, ops in ipairs {
          { updated = item },
          { removed = { [2] = "item" } },
          { inserted = { extra = true } },
          { moved = { [1] = { id = "item" }, [3] = { id = "item" } } },
          { updated = { [0] = item } },
          { removed = "item" },
        } do
          assert(not pcall(b.patch, b, 1, ops), "accepted malformed " .. next(ops))
          assert(b.revision == 1)
        end
        assert(b:patch(1, { updated = {}, removed = { "item" } }) == 2)
    "#).unwrap();
}

#[test]
fn document_drags_require_current_source_bytes_even_before_repaint() {
    use naive_client::{DocumentPoint, DocumentSelection};
    let mut runtime = parse(
        r#"
        local ui = naive.ui
        local resource = naive.resources.create { render = function() end }
        local b = naive.buffers.get_or_create(resource, "report")
        function replace(text)
          b:replace { {id="item", lines={{id="title", text=text}}} }
        end
        replace("a界🍊é")
        ui.root(function() return ui.document {key="report", buffer=b} end)
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    let pane = &runtime.compose(&mut app, 40, 12)[0];
    let panel = pane.id;
    let row = &pane.document().unwrap().rows[0].geometry;
    let point = |byte| DocumentPoint {
        item: "item".into(),
        line: "title".into(),
        byte,
        row_index: None,
    };
    let drag = |row: &naive_ui::SourceRow, byte| {
        Command::SelectDocument(
            panel,
            Box::new(DocumentSelection {
                generation: row.generation,
                revision: row.revision,
                anchor: point(1),
                cursor: point(byte),
            }),
        )
    };
    let current = drag(row, 4);
    let invalid = drag(row, 2);
    let mut stale = current.clone();
    if let Command::SelectDocument(_, range) = &mut stale {
        range.revision += 1;
    }
    run(&mut runtime, &mut app, stale);
    run(&mut runtime, &mut app, invalid);
    assert_eq!(notification(&runtime), None);
    runtime.lua.load("replace('changed')").exec().unwrap();
    run(&mut runtime, &mut app, current);
    assert_eq!(notification(&runtime), None);
    let pane = &runtime.compose(&mut app, 40, 12)[0];
    assert!(!app.visual_selection());
    let fresh = drag(&pane.document().unwrap().rows[0].geometry, 4);
    run(&mut runtime, &mut app, fresh);
    runtime.compose(&mut app, 40, 12);
    assert!(!app.visual_selection());
    runtime
        .lua
        .load(r#"assert(naive.registers.get().text == "hang")"#)
        .exec()
        .unwrap();
}

#[test]
fn layout_focus_follows_the_requested_group_between_draft_and_terminal() {
    use naive_client::{TerminalPlacement, TerminalSpec};
    let mut rt = parse(
        r#"
        local ui = naive.ui
        right = "draft"
        ui.root(function(ctx)
          local conversation = ctx.session.conversation
          local pane = ui.windows { key = right,
            resource = right == "pty" and ctx.terminals[1].resource or conversation,
            render = function(win)
              if right ~= "draft" then return win:view() end
              return ui.column { win:view(), require("naive.components.composer")(ctx) }
            end }
          return ui.split { key = "pair", ui.windows { key="left", resource=conversation }, pane }
        end)
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.open("/work".into());
    app.show_terminal(
        TerminalSpec {
            host: None,
            cwd: "/work".into(),
            argv: vec![],
        },
        TerminalPlacement::Reuse,
    )
    .unwrap();
    let left = rt.compose(&mut app, 101, 25)[0].id;
    let switch = |rt: &mut Runtime, app: &mut App, key: &str| {
        rt.run_action(
            app,
            "naive.eval",
            "run",
            &format!("right='{key}'; naive.windows.focus_group(right)"),
        )
        .unwrap();
        assert_eq!(app.focused_group(), Some(key));
        let panes = rt.compose(app, 101, 25);
        assert_eq!(app.focused_group(), Some(key));
        assert_eq!(panes[0].id, left);
        let id = panes[1].id;
        assert_eq!(app.notice(), None);
        assert_eq!(app.panels.owner(app.panel()), id);
        id
    };
    let draft = switch(&mut rt, &mut app, "draft");
    run(&mut rt, &mut app, Command::Insert);
    assert_eq!(app.mode(), Mode::Insert);
    let pty = switch(&mut rt, &mut app, "pty");
    assert_eq!(app.mode(), Mode::Terminal);
    let fresh = switch(&mut rt, &mut app, "fresh");
    assert_ne!(fresh, draft);
    assert_eq!(app.mode(), Mode::Normal);
    assert_eq!(switch(&mut rt, &mut app, "draft"), draft);
    assert_eq!(
        (app.panel(), app.mode()),
        (app.panels.prompt(), Mode::Insert)
    );
    assert_eq!(switch(&mut rt, &mut app, "pty"), pty);
    assert_eq!(app.mode(), Mode::Terminal);
    rt.run_action(
        &mut app,
        "naive.eval",
        "run",
        "right='fresh'; naive.windows.focus_group('absent')",
    )
    .unwrap();
    rt.compose(&mut app, 101, 25);
    assert_eq!(app.panel(), left);
}

#[test]
fn responsive_layout_sees_the_focused_terminal_and_releases_it_on_error() {
    use naive_client::{TerminalPlacement, TerminalSpec};
    let mut rt = parse(
        r#"
        local ui = naive.ui
        ui.root(function(ctx)
          local shell = ctx.terminals[1].resource
          local window = ui.windows { key = "shell", resource = shell }
          if ctx.width == 80 then return window end
          assert(naive.terminals.current().resource == shell)
          return ui.responsive(function(width)
            local live = naive.terminals.list()
            assert(#live == 1 and live[1].resource == shell, "missing terminal list")
            local current = naive.terminals.current()
            assert(current and current.resource == shell and current.host == "remote")
            if width == 82 then error("responsive failed") end
            return window
          end)
        end)
        "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.show_terminal(
        TerminalSpec {
            host: Some("remote".into()),
            cwd: "/work".into(),
            argv: vec![],
        },
        TerminalPlacement::Reuse,
    )
    .unwrap();
    rt.compose(&mut app, 80, 24);
    assert!(app.focused_terminal().is_some());
    rt.compose(&mut app, 81, 24);
    assert_eq!(app.notice(), None);
    assert!(rt.lua.app_data_ref::<crate::runtime::Terminals>().is_none());
    rt.compose(&mut app, 82, 24);
    assert!(app.notice().unwrap().contains("responsive failed"));
    assert!(rt.lua.app_data_ref::<crate::runtime::Terminals>().is_none());
}

#[test]
fn responsive_scope_shares_only_mounted_windows_at_the_allocated_size() {
    let mut rt = parse(
        r#"
        local ui, scope = naive.ui, {}
        ui.root(function(ctx)
          local function pane(key, shared)
            return ui.windows { key=key, scope=shared and scope or nil, resource=ctx.session.conversation,
              render=function(win, visible)
                assert(win.group==key and #visible==(shared and 2 or 1))
                if shared then
                  assert(visible[1].group=="left" and visible[2].group=="right")
                  assert(visible[1].state and visible[2].state)
                end
                return win:view()
              end }
          end
          return ui.split {key="outer",size=30,pane("other"),
            ui.responsive(function(w,h)
              assert(w==ctx.width-31 and h==ctx.height)
              if w<50 then return pane("single") end
              return ui.split {key="inner",pane("left",true),pane("right",true)}
            end)}
        end)
        "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.open("/work".into());
    for (width, count) in [(100, 3), (75, 2), (100, 3)] {
        rt.compose(&mut app, width, 24);
        assert_eq!(
            app.window_leaves().iter().filter(|w| w.visible).count(),
            count
        );
        assert_eq!(app.notice(), None);
    }
}

#[test]
fn layout_resize_retains_ratios_and_releases_only_the_requested_split() {
    let mut rt = parse(
        r#"
        local ui = naive.ui
        ui.root(function(ctx)
          return ui.split { key="sidebar", size=30, ui.text("Files"),
            ui.split {key="pair", ui.windows {key="a", resource=ctx.session.conversation},
              ui.windows {key="b", resource=ctx.session.conversation} } }
        end)
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.open("/work".into());
    let widths = |rt: &mut Runtime, app: &mut App, width| {
        let panes = rt.compose(app, width, 24);
        [
            panes[0].bounds.width,
            panes[1].bounds.width,
            panes[2].bounds.width,
        ]
    };
    assert_eq!(widths(&mut rt, &mut app, 132), [30, 50, 50]);
    for (code, expected) in [
        ("naive.windows.focus_group('b')", [30, 50, 50]),
        ("naive.windows.resize(10)", [30, 40, 60]),
        ("naive.windows.resize_cells('left', 5)", [30, 35, 65]),
        ("naive.windows.release_split('pair')", [30, 50, 50]),
    ] {
        rt.run_action(&mut app, "naive.eval", "run", code).unwrap();
        assert_eq!(
            widths(&mut rt, &mut app, 232),
            [30, 2 * expected[1], 2 * expected[2]]
        );
        assert_eq!(widths(&mut rt, &mut app, 132), expected);
    }
}

fn switch_shared_draft(returning: bool) {
    let mut rt = parse(
        r#"
        local ui = naive.ui
        ui.root(function(ctx)
          return ui.windows { key = group, resource = ctx.session.conversation,
            render = function(win)
              return ui.column { win:view(), require("naive.components.composer")(ctx) }
            end }
        end)
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.open("/work".into());
    let switch = |rt: &mut Runtime, app: &mut App, key: &str| {
        rt.run_action(
            app,
            "naive.eval",
            "run",
            &format!("group='{key}'; naive.windows.focus_group(group)"),
        )
        .unwrap();
        let id = rt.compose(app, 80, 24)[0].id;
        assert_eq!(app.notice(), None);
        assert_eq!(app.panels.owner(app.panel()), id);
        id
    };
    let saved = returning.then(|| switch(&mut rt, &mut app, "b"));
    let a = switch(&mut rt, &mut app, "a");
    run(&mut rt, &mut app, Command::Insert);
    let draft = app.panel();
    assert_eq!((draft, app.mode()), (app.panels.prompt(), Mode::Insert));
    let b = switch(&mut rt, &mut app, "b");
    assert_ne!(a, b);
    if let Some(saved) = saved {
        assert_eq!(b, saved);
    }
    assert_eq!(app.panels.owner(draft), b);
    assert_eq!((app.panel(), app.mode()), (b, Mode::Normal));
    assert_eq!(switch(&mut rt, &mut app, "a"), a);
    assert_eq!((app.panel(), app.mode()), (draft, Mode::Insert));
}

#[test]
fn layout_shared_draft_starts_fresh_group_in_normal_mode() {
    switch_shared_draft(false);
}

#[test]
fn layout_shared_draft_preserves_returning_groups_normal_focus() {
    switch_shared_draft(true);
}

#[test]
fn layout_ratio_accumulates_percentage_steps_and_round_trips() {
    let mut rt = parse(
        r#"
        local ui = naive.ui
        ui.root(function(ctx)
          return ui.split { key="pair", ui.windows {key="a", resource=ctx.session.conversation},
            ui.text("Info") }
        end)
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.open("/work".into());
    assert_eq!(rt.compose(&mut app, 36, 24)[0].bounds.width, 18);
    let mut resize = |amount| {
        rt.run_action(
            &mut app,
            "naive.eval",
            "run",
            &format!("naive.windows.resize({amount})"),
        )
        .unwrap();
        rt.compose(&mut app, 36, 24)[0].bounds.width
    };
    assert_eq!(resize(10), 21);
    assert_eq!(resize(-10), 18);
    for _ in 0..9 {
        resize(1);
    }
    assert_eq!(resize(1), 21);
    assert_eq!(rt.compose(&mut app, 101, 24)[0].bounds.width, 60);
    for _ in 0..2 {
        rt.run_action(&mut app, "naive.eval", "run", "naive.windows.resize(-1)")
            .unwrap();
    }
    assert_eq!(rt.compose(&mut app, 101, 24)[0].bounds.width, 58);
}

#[test]
fn layout_nested_minima_clamp_drag_and_one_action_releases_the_subtree() {
    use naive_client::WindowAction::DragDivider;
    let mut rt = parse(
        r#"
        local ui = naive.ui
        ui.root(function(ctx)
          return ui.split { key="outer", size=60, min_first=25,
            ui.split {key="inner", min_first=10, min_second=14,
              ui.windows {key="a", resource=ctx.session.conversation},
              ui.windows {key="b", resource=ctx.session.conversation} },
            ui.text("Info") }
        end)
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    app.open("/work".into());
    let panes = rt.compose(&mut app, 101, 24);
    let ids = [panes[0].id, panes[1].id];
    let outer = app.divider_at(60, 2).unwrap();
    rt.try_window_action(&mut app, DragDivider(outer, 0, 2))
        .unwrap();
    let panes = rt.compose(&mut app, 101, 24);
    assert_eq!(app.notice(), None);
    assert_eq!(
        [
            panes[0].bounds.width,
            panes[1].bounds.width,
            panes[2].bounds.width
        ],
        [10, 14, 75]
    );
    assert!(app.divider_at(25, 2).is_some());
    rt.try_window_action(&mut app, DragDivider(outer, 50, 2))
        .unwrap();
    rt.compose(&mut app, 101, 24);
    let inner = app.divider_at(25, 2).unwrap();
    rt.try_window_action(&mut app, DragDivider(inner, 12, 2))
        .unwrap();
    let panes = rt.compose(&mut app, 101, 24);
    assert_eq!([panes[0].bounds.width, panes[1].bounds.width], [12, 37]);
    rt.run_action(
        &mut app,
        "naive.eval",
        "run",
        r#"
      local w = naive.windows
      w.release("a")
      w.release_split("inner")
      w.release("b")
      w.release_split("outer")
    "#,
    )
    .unwrap();
    let panes = rt.compose(&mut app, 101, 24);
    assert_eq!(app.notice(), None);
    assert_ne!(panes[0].id, ids[0]);
    assert_ne!(panes[1].id, ids[1]);
    assert_eq!([panes[0].bounds.width, panes[1].bounds.width], [30, 29]);
}

#[test]
fn hidden_terminal_split_reveals_the_original_leaf() {
    use naive_client::{TerminalPlacement::Split, TerminalSpec, TerminalSplit};
    for hidden in ["zoom", "narrow", "tab"] {
        let config = parse("").unwrap();
        let mut rt = config.runtime;
        let mut app = App::default();
        app.open("/work".into());
        rt.compose(&mut app, 120, 26);
        let home = app.panel();
        let shell = TerminalSpec {
            host: None,
            cwd: "/work".into(),
            argv: vec![],
        };
        let mut split = TerminalSplit {
            target: home,
            side_by_side: true,
        };
        app.show_terminal(shell.clone(), Split(split)).unwrap();
        let id = app.panel();
        let resource = app.terminals()[0].resource;
        rt.compose(&mut app, 120, 26);
        run(&mut rt, &mut app, Command::Normal);
        run(&mut rt, &mut app, Command::FocusPanel(home));
        let width = if hidden == "narrow" { 22 } else { 120 };
        if hidden == "zoom" {
            run(&mut rt, &mut app, window_key(&config.keymap, "<C-w>z"));
        } else if hidden == "tab" {
            app.show_terminal(shell.clone(), naive_client::TerminalPlacement::Window)
                .unwrap();
        }
        rt.compose(&mut app, width, 26);
        if hidden == "tab" {
            split.target = app.panel();
        }
        assert!(!app.terminal_visible(resource), "{hidden}");
        assert_eq!(
            app.show_terminal(
                shell,
                naive_client::TerminalPlacement::Resume(resource, Some(split))
            ),
            Ok(None),
            "{hidden}"
        );
        rt.compose(&mut app, width, 26);
        assert_eq!(app.panel(), id, "{hidden}");
        assert!(app.terminal_visible(resource));
        rt.compose(&mut app, 120, 26);
        assert_eq!(
            app.window_leaves()
                .iter()
                .filter(|w| app
                    .window_terminal(w.id)
                    .is_some_and(|t| t.resource == resource))
                .count(),
            1
        );
        assert_eq!(app.notice(), None);
    }
}

#[test]
fn zoom_ignores_drag_input_from_a_hidden_divider() {
    use naive_client::WindowAction::DragDivider;
    let mut rt = parse("").unwrap().runtime;
    let mut app = App::default();
    app.open("/work".into());
    rt.compose(&mut app, 92, 24);
    rt.run_action(
        &mut app,
        "naive.eval",
        "run",
        "naive.windows.split('right')",
    )
    .unwrap();
    rt.compose(&mut app, 92, 24);
    let sidebar = app.divider_at(30, 3).unwrap();
    let x = 61;
    let handle = app.divider_at(x, 3).unwrap();
    rt.try_window_action(&mut app, DragDivider(handle, x + 5, 3))
        .unwrap();
    rt.compose(&mut app, 92, 24);
    assert_eq!(app.divider_at(x + 5, 3), Some(handle));
    rt.run_action(&mut app, "naive.eval", "run", "naive.windows.zoom()")
        .unwrap();
    rt.compose(&mut app, 92, 24);
    assert_eq!(app.window_leaves().iter().filter(|w| w.visible).count(), 1);
    assert_eq!(app.divider_at(30, 3), Some(sidebar));
    assert!(app.divider_at(x + 5, 3).is_none());
    rt.try_window_action(&mut app, DragDivider(handle, x - 5, 3))
        .unwrap();
    rt.run_action(&mut app, "naive.eval", "run", "naive.windows.zoom()")
        .unwrap();
    rt.compose(&mut app, 92, 24);
    assert_eq!(app.window_leaves().iter().filter(|w| w.visible).count(), 2);
    assert!(app.divider_at(x + 5, 3).is_some());
    assert!(app.divider_at(x - 5, 3).is_none());
    assert_eq!(app.notice(), None);
}

#[test]
fn ipc_zoom_uses_the_migrated_split_and_reports_failure_without_a_split() {
    use naive_client::{TerminalPlacement, TerminalSpec, TerminalSplit};
    let mut rt = parse("").unwrap().runtime;
    let mut app = App::default();
    app.open("/work".into());
    rt.compose(&mut app, 120, 26);
    let home = app.panel();
    assert!(rt.try_zoom(&mut app).is_err());
    app.show_terminal(
        TerminalSpec {
            host: None,
            cwd: "/work".into(),
            argv: vec![],
        },
        TerminalPlacement::Split(TerminalSplit {
            target: home,
            side_by_side: true,
        }),
    )
    .unwrap();
    let shell = app.panel();
    rt.compose(&mut app, 120, 26);
    rt.run_action(
        &mut app,
        "naive.eval",
        "run",
        "assert(naive.windows.current().independent == false)",
    )
    .unwrap();
    for zoom in [true, false] {
        rt.try_zoom(&mut app).unwrap();
        let panes = rt.compose(&mut app, 120, 26);
        assert_eq!(panes.iter().any(|p| p.id == home), !zoom);
        assert_eq!(app.panel(), shell);
        assert_eq!(app.mode(), Mode::Terminal);
        assert_eq!(app.notice(), None);
    }
}

#[test]
fn terminal_tab_capture_survives_switches_in_both_modes() {
    use naive_client::{TerminalPlacement, TerminalSpec};
    let config = parse("").unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/work".into());
    rt.compose(&mut app, 120, 26);
    run(&mut rt, &mut app, Command::Insert);
    app.show_terminal(
        TerminalSpec {
            host: None,
            cwd: "/work".into(),
            argv: vec![],
        },
        TerminalPlacement::Window,
    )
    .unwrap();
    rt.compose(&mut app, 120, 26);
    let shell = app.panel();
    for mode in [Mode::Terminal, Mode::Normal] {
        if mode == Mode::Normal {
            run(&mut rt, &mut app, Command::Normal);
        }
        run(&mut rt, &mut app, window_key(&config.keymap, "<prefix>1"));
        rt.compose(&mut app, 120, 26);
        assert_eq!(app.mode(), Mode::Insert);
        assert_eq!(app.panel(), app.panels.prompt());
        run(&mut rt, &mut app, window_key(&config.keymap, "<prefix>2"));
        rt.compose(&mut app, 120, 26);
        assert_eq!(app.panel(), shell);
        assert_eq!(app.mode(), mode);
    }
}

#[test]
fn restart_rejects_malformed_session_roots_before_installing_them() {
    for bad in ["leaf", "key", "index"] {
        let mut app = App::default();
        app.open("/work".into());
        let uuid = app.current().unwrap().uuid.to_string();
        let leaf = serde_json::json!({"kind":"window","key":"workspace:1","resource":{"conversation":uuid}});
        let root = if bad == "leaf" {
            leaf
        } else {
            serde_json::json!({
                "kind":"tabs","name":"session","key":if bad=="key" {"foreign"} else {"workspace:1:tabs"},
                "children":[leaf],"active":if bad=="index" {2} else {1}
            })
        };
        let records=serde_json::json!([{"session":uuid,"layout":{"prefix":"workspace:1","serial":0,"root":root}}]).to_string();
        let (mut app, first) = App::restore(app.saved_state());
        let mut rt = parse("naive.notify = function(text) notice = text end")
            .unwrap()
            .runtime;
        rt.restarted(format!("naive:views:1:{}:{records}0", records.len()))
            .unwrap();
        run(&mut rt, &mut app, first);
        rt.update(&mut app, Msg::Timer);
        rt.compose(&mut app, 120, 26);
        rt.lua.load("original=naive.tabs.tree()").exec().unwrap();
        for _ in 0..4 {
            rt.update(&mut app, Msg::Timer);
            rt.compose(&mut app, 120, 26);
        }
        assert!(
            rt.lua
                .load("return original==naive.tabs.tree()")
                .eval::<bool>()
                .unwrap(),
            "{bad}"
        );
        assert_eq!(app.panel(), app.panels.transcript());
        assert_eq!(
            rt.lua.globals().get::<String>("notice").unwrap(),
            "Skipping invalid pane layout"
        );
    }
}

#[test]
fn mode_and_notice_follow_the_frame_without_rebuilding_the_root() {
    let mut config = parse(
        r#"
        local ui = naive.ui
        layouts = 0
        ui.root(function(ctx)
          assert(ctx.surfaces == nil and ctx.panels == nil)
          layouts = layouts + 1
          initial = naive.mode() .. "/" .. (naive.notice() or "")
          return ui.column {
            ui.input { key = "draft", buffer = ctx.draft, vim = true, on_submit = function() end },
            ui.text(function()
              return { { ui.span(naive.mode() .. "/" .. (naive.notice() or "")) } }
            end, { height = 1 }),
          }
        end)
        naive.keymap.set("n", "<leader>b", function()
          action = naive.mode() .. "/" .. (naive.notice() or "")
        end)
    "#,
    )
    .unwrap();
    let rt = &mut config.runtime;
    let mut app = App::default();
    app.open("/project".into());
    app.notify("hello".into());
    let draw = |rt: &mut Runtime, app: &mut App| {
        rt.compose(app, 80, 12)
            .last()
            .unwrap()
            .text()
            .unwrap()
            .lines[0]
            .spans[0]
            .text
            .clone()
    };
    assert_eq!(draw(rt, &mut app), "normal/hello");
    assert_eq!(
        rt.lua.globals().get::<String>("initial").unwrap(),
        "normal/hello"
    );
    let prompt = app.panels.prompt();
    run(rt, &mut app, Command::FocusPanel(prompt));
    draw(rt, &mut app);
    let layouts = rt.lua.globals().get::<usize>("layouts").unwrap();
    run(rt, &mut app, Command::Insert);
    assert_eq!(draw(rt, &mut app), "insert/");
    run(rt, &mut app, Command::Normal);
    app.notify("ready".into());
    assert_eq!(draw(rt, &mut app), "normal/ready");
    assert_eq!(rt.lua.globals().get::<usize>("layouts").unwrap(), layouts);
    let read = rt
        .lua
        .load("return function() action = naive.mode() .. '/' .. naive.notice() end")
        .eval()
        .unwrap();
    rt.invoke(&mut app, read, false, ()).unwrap();
    assert_eq!(
        rt.lua.globals().get::<String>("action").unwrap(),
        "normal/ready"
    );
    run(rt, &mut app, leader_callback(&config.keymap, 'b'));
    assert_eq!(app.notice(), None);
    assert_eq!(rt.lua.globals().get::<String>("action").unwrap(), "normal/");
}

#[test]
fn list_motion_reuses_the_root_and_a_mapping_can_redraw_it() {
    let mut rt = parse(
        r#"
        local ui = naive.ui
        local b = naive.buffers.get_or_create(naive.resources.create{render=function() end},"words")
        b:replace{{id="a",lines={{id="r",text="one two"}}}}
        builds = 0
        local status = "before"
        naive.keymap.set("n","j",function() status = "after" end,{buffer=b})
        ui.root(function()
          builds = builds + 1
          return ui.column{ui.document{key="words",buffer=b},ui.text({status},{height=1})}
        end)
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    let panel = rt.compose(&mut app, 80, 20)[0].id;
    run(&mut rt, &mut app, Command::FocusPanel(panel));
    let generation = rt.compose(&mut app, 80, 20)[0]
        .document()
        .unwrap()
        .generation;
    let builds = rt.lua.globals().get::<usize>("builds").unwrap();
    run(
        &mut rt,
        &mut app,
        Command::ListKey(panel, "w".into(), Some(generation)),
    );
    let generation = rt.compose(&mut app, 80, 20)[0]
        .document()
        .unwrap()
        .generation;
    rt.lua
        .load("assert(naive.ui.document_state('words').cursor.byte == 4)")
        .exec()
        .unwrap();
    assert_eq!(rt.lua.globals().get::<usize>("builds").unwrap(), builds);
    run(
        &mut rt,
        &mut app,
        Command::ListKey(panel, "j".into(), Some(generation)),
    );
    assert_eq!(
        rt.compose(&mut app, 80, 20)[1].text().unwrap().lines[0].spans[0].text,
        "after"
    );
}

#[test]
fn measured_text_resizes_across_a_rule_and_collapses_on_cached_draws() {
    let mut rt = parse(
        r#"
        local ui = naive.ui
        count = 2
        ui.root(function()
          return ui.frame { border = "single", ui.column {
            ui.text(function(width, height)
              assert(width == 18 and height == 6)
              local rows = {}
              for i=1,count do rows[i] = "row" .. i end
              return rows, 25
            end, {height = "content"}),
            ui.rule(),
            ui.input { key = "body", on_submit = print },
          }}
        end)
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    for (count, rows) in [(2, 2), (0, 0), (20, 6), (1, 1)] {
        rt.lua.globals().set("count", count).unwrap();
        let panes = rt.compose(&mut app, 20, 10);
        assert_eq!(panes.len(), 4, "{:?}", app.notice());
        assert_eq!(panes[1].bounds.height, rows);
        assert_eq!(panes[1].text().unwrap().redraw_after.is_some(), rows > 0);
        assert!(matches!(panes[2].content, naive_ui::PaneContent::Rule));
        assert_eq!(panes[2].bounds.y, 1 + rows);
        assert_eq!(panes[3].bounds.height, 7 - rows);
        assert_eq!(panes[3].id, app.panel());
    }
}

#[test]
fn float_and_workspace_measure_wrapped_text_at_the_inner_frame_width() {
    let mut rt = parse(
        r#"
        local ui = naive.ui
        local function view()
          return ui.frame {padding = 2, ui.column {
            ui.text(function(w,h)
              assert(w == 8 and h == 5)
              return {"aaa bbb ccc"}, 11
            end, {wrap=true, height="content"}),
            ui.text("below"),
          }}
        end
        ui.root(view)
        function open_dialog() naive.ui.float {width=12,height=8,view=view()} end
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    let panes = rt.compose(&mut app, 12, 8);
    let text = panes[1].bounds;
    assert_eq!(
        text,
        Bounds {
            x: 2,
            y: 1,
            width: 8,
            height: 2
        }
    );
    rt.run_action(&mut app, "naive.eval", "run", "open_dialog()")
        .unwrap();
    let dialog = rt.float(&mut app, 12, 8).unwrap();
    assert_eq!(dialog.views[1].0, text);
    assert_eq!(
        dialog.redraw_after,
        Some(std::time::Duration::from_millis(11))
    );
}

#[test]
fn scrolling_long_text_reaches_the_last_row_and_clamps_after_resize() {
    let mut runtime = parse(
        r#"
      naive.ui.root(function()
        return naive.ui.scroll {key = "log", text = ("line\n"):rep(66000) .. "last"}
      end)
    "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    let log = runtime.compose(&mut app, 30, 2)[0].id;
    run(
        &mut runtime,
        &mut app,
        Command::ScrollPanel {
            panel: log,
            step: 70000,
            height: 2,
        },
    );
    for height in [2, 8] {
        let panes = runtime.compose(&mut app, 30, height);
        let lines = &panes[0].text().unwrap().lines;
        assert_eq!(lines.len(), usize::from(height));
        assert_eq!(lines.last().unwrap().spans[0].text, "last");
    }
}
