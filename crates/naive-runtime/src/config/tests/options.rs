use super::*;
use naive_client::{Action, AgentEvent, Change, ConversationRef, OptionChoice, OptionSpec};
use naive_ui::Workspace;

fn spec(id: &str, choices: Vec<OptionChoice>) -> OptionSpec {
    OptionSpec {
        id: id.into(),
        name: id.to_uppercase(),
        default: choices[0].id.clone(),
        strict: false,
        choices,
    }
}

fn choice(id: &str, options: Vec<OptionSpec>) -> OptionChoice {
    OptionChoice {
        id: id.into(),
        label: id.to_uppercase(),
        detail: String::new(),
        options,
    }
}

fn catalog() -> Vec<OptionSpec> {
    let levels = |ids: &[&str]| {
        vec![spec(
            "reasoning",
            ids.iter().map(|id| choice(id, vec![])).collect(),
        )]
    };
    vec![
        spec(
            "model",
            vec![
                choice("large", levels(&["low", "ultra"])),
                choice("small", levels(&["low", "high"])),
            ],
        ),
        spec(
            "permissions",
            vec![choice("workspace", vec![]), choice("full", vec![])],
        ),
    ]
}

fn selected_options(app: &App) -> Vec<&str> {
    app.options(app.current().unwrap().id)
        .into_iter()
        .map(|(_, choice)| choice.id.as_str())
        .collect()
}

fn submit(rt: &mut Runtime, app: &mut App) -> naive_client::Settings {
    let session = app.current().unwrap().id;
    let text = "test".into();
    run(rt, app, Command::SetDraft { session, text });
    let Effect::Agent(Action::Submit(submission)) = run(rt, app, Command::Submit) else {
        panic!()
    };
    submission.options
}

#[test]
fn pickers_set_options_for_one_session_and_the_next_prompt_uses_them() {
    let config = parse(
        r#"naive.backends.setup("codex", { reasoning = "high", permissions = "workspace" })"#,
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.default_backend = config.backends.default.clone();
    app.option_defaults = config.backends.options.clone();
    app.open("/a".into());
    let first = app.current().unwrap().id;
    assert_eq!(app.backend(first), "codex");
    let model = window_key(&config.keymap, "gam");
    run(&mut rt, &mut app, model.clone());
    assert!(app.float().is_none() && notification(&rt).unwrap().contains("not listed"));

    rt.update(&mut app, Msg::BackendOptions("codex".into(), catalog()));
    assert_eq!(selected_options(&app), ["large", "low", "workspace"]);
    run(&mut rt, &mut app, model);
    let rows = shown(&mut rt, &mut app).rows;
    assert!(rows.len() == 2 && rows[0].contains("● LARGE") && rows[1].contains("  SMALL"));
    filter(&mut rt, &mut app, "small");
    let enter = FloatAction::Key("<CR>".into());
    let command = Command::Float(app.float().unwrap().id(), enter);
    let update = rt.update(&mut app, Msg::Command(command));
    assert!(update.persist && app.float().is_none());
    assert_eq!(selected_options(&app), ["small", "high", "workspace"]);

    run(&mut rt, &mut app, window_key(&config.keymap, "gam"));
    assert_eq!(shown(&mut rt, &mut app).selected, Some(1));
    press(&mut rt, &mut app, "<C-c>");

    run(&mut rt, &mut app, window_key(&config.keymap, "gaa"));
    filter(&mut rt, &mut app, "perm");
    press(&mut rt, &mut app, "<CR>");
    filter(&mut rt, &mut app, "full");
    press(&mut rt, &mut app, "<CR>");
    let options = submit(&mut rt, &mut app);
    assert_eq!(
        options.values().collect::<Vec<_>>(),
        ["small", "full", "high"]
    );
    assert_eq!(options.len(), 3);

    app.open("/b".into());
    assert!(app.current().unwrap().meta.options.is_empty());
    assert_eq!(selected_options(&app), ["large", "low", "workspace"]);
    assert_eq!(app.sessions()[first.index()].meta.options.len(), 2);
    let mut unlisted = App::default();
    unlisted.default_backend = "codex".into();
    unlisted.option_defaults = config.backends.options;
    unlisted.open("/a".into());
    assert_eq!(submit(&mut rt, &mut unlisted)["reasoning"], "high");
}

#[test]
fn one_callback_can_set_several_options() {
    let config = parse(
        r#"naive.keymap.set("n", "<leader>ac", function()
          naive.sessions.set_option("model", "small")
          naive.sessions.set_option("reasoning", "high")
        end)"#,
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.default_backend = config.backends.default.clone();
    app.open("/a".into());
    rt.update(&mut app, Msg::BackendOptions("codex".into(), catalog()));
    let update = rt.update(&mut app, Msg::Command(window_key(&config.keymap, " ac")));
    assert!(update.persist);
    assert_eq!(app.notice(), None);
    let chosen = &app.current().unwrap().meta.options;
    assert_eq!(chosen["model"], "small");
    assert_eq!(chosen["reasoning"], "high");
}

#[test]
fn shared_defaults_cover_every_backend_and_its_own_values_win() {
    let config = parse(
        r#"
        naive.backends.setup("claude", { permissions = "plan" })
        naive.backends.setup("*", { permissions = "full", reasoning = "high" })
        naive.backends.setup("codex", { reasoning = "low" })
        "#,
    )
    .unwrap();
    let value = |backend: &str, id: &str| config.backends.options[backend].values[id].clone();
    assert_eq!(value("codex", "permissions"), "full");
    assert_eq!(value("codex", "reasoning"), "low");
    assert_eq!(value("claude", "permissions"), "plan");
    assert_eq!(value("claude", "reasoning"), "high");
    assert_eq!(value("opencode", "reasoning"), "high");
    assert_eq!(value("antigravity", "reasoning"), "high");
    assert_eq!(config.backends.options.len(), 4);
}

#[test]
fn unlisted_wildcard_restrictions_reach_the_backend_without_catalog_warnings() {
    for provider in ["antigravity", "opencode"] {
        for permission in ["full", "read-only"] {
            let mut config = parse(&format!(
                r#"naive.backends.setup("*", {{ permissions = "{permission}", reasoning = "high" }})"#
            )).unwrap();
            let mut app = App::default();
            app.default_backend = provider.into();
            app.option_defaults = config.backends.options;
            app.open("/a".into());
            let id = app.current().unwrap().id;
            assert_eq!(app.settings(id)["permissions"], permission);
            let mut specs = catalog();
            specs.pop();
            app.update(Msg::BackendOptions(provider.into(), specs));
            assert_eq!(app.notice(), None);
            assert_eq!(
                submit(&mut config.runtime, &mut app)["permissions"],
                permission
            );
        }
    }
    let config = parse(
        r#"
        naive.backends.setup("*", { permissions = "full" })
        naive.backends.setup("opencode", { permissions = "full" })
    "#,
    )
    .unwrap();
    let mut app = App::default();
    app.option_defaults = config.backends.options;
    app.update(Msg::BackendOptions("opencode".into(), vec![]));
    assert_eq!(app.notice(), Some("opencode has no option \"permissions\""));
}

#[test]
fn unknown_settings_are_reported() {
    for (source, expected) in [
        (r#"naive.backends.setup("codx", {})"#, "Unknown backend"),
        (
            r#"naive.backends.setup("codex", { model = {} })"#,
            "string or boolean for backend setting model",
        ),
    ] {
        let error = parse(source).err().unwrap().to_string();
        assert!(error.contains(expected), "{error}");
    }
    for (id, value, expected) in [
        ("modle", "large", "no option \"modle\""),
        ("model", "huge", "no model \"huge\""),
    ] {
        let mut app = App::default();
        app.option_defaults
            .entry("codex".into())
            .or_default()
            .values
            .insert(id.into(), value.into());
        app.update(Msg::BackendOptions("codex".into(), catalog()));
        assert!(app.notice().unwrap().contains(expected));
    }
}

#[test]
fn leader_ay_approves_only_requests_that_offer_it() {
    let config = parse("").unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.open("/a".into());
    submit(&mut rt, &mut app);
    let run_id = app.current().unwrap().active_turn().unwrap().id;
    let turn = |rt: &mut Runtime, app: &mut App, change| {
        rt.update(app, Msg::Agent(AgentEvent::turn(run_id, change)));
        rt.compose(app, 110, 24);
    };
    turn(
        &mut rt,
        &mut app,
        Change::Started(ConversationRef {
            provider: "codex".into(),
            native_id: "a".into(),
        }),
    );
    let request = |id: &str, action: &str| {
        Change::Requested(naive_client::Request {
            data: Default::default(),
            id: id.into(),
            kind: "approval".into(),
            title: "Approval".into(),
            description: String::new(),
            responding: false,
            actions: vec![naive_client::RequestAction {
                id: action.into(),
                detail: None,
                label: action.into(),
            }],
        })
    };
    let approve = window_key(&config.keymap, "gay");
    turn(&mut rt, &mut app, request("one", "decline"));
    assert_eq!(run(&mut rt, &mut app, approve.clone()), Effect::None);
    turn(&mut rt, &mut app, Change::Resolved("one".into()));
    turn(&mut rt, &mut app, request("two", "approve"));
    let effect = run(&mut rt, &mut app, approve);
    assert!(matches!(effect, Effect::Agent(Action::Respond(r)) if r.action == "approve"));
}

#[test]
fn command_line_completes_settings_and_applies_only_on_enter() {
    let config = parse("").unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.default_backend = "codex".into();
    app.open("/a".into());
    rt.update(&mut app, Msg::BackendOptions("codex".into(), catalog()));

    let panel = window_key(&config.keymap, ":");
    run(&mut rt, &mut app, panel.clone());
    filter(&mut rt, &mut app, "se");
    press(&mut rt, &mut app, "<Tab>");
    assert_eq!(app.float().unwrap().text, "set ");
    let menu = shown(&mut rt, &mut app);
    assert!(menu.title.contains("Commands"));
    assert!(menu.rows[0].contains("model") && menu.rows[0].contains("large"));
    filter(&mut rt, &mut app, "set mo");
    press(&mut rt, &mut app, "<Tab>");
    assert_eq!(app.float().unwrap().text, "set model=");
    let choices = shown(&mut rt, &mut app);
    assert!(choices.rows[0].contains("● large"));
    press(&mut rt, &mut app, "<Down>");
    press(&mut rt, &mut app, "<Tab>");
    assert_eq!(app.float().unwrap().text, "set model=small");
    assert!(app.current().unwrap().meta.options.is_empty());
    press(&mut rt, &mut app, "<CR>");
    assert!(app.float().is_none());

    run(&mut rt, &mut app, panel.clone());
    filter(&mut rt, &mut app, "set reasoning=ultra");
    press(&mut rt, &mut app, "<CR>");
    assert!(shown(&mut rt, &mut app).rows[0].contains("No matching value"));
    filter(&mut rt, &mut app, "set reasoning=high");
    press(&mut rt, &mut app, "<CR>");
    run(&mut rt, &mut app, panel);
    filter(&mut rt, &mut app, "set permissions full");
    press(&mut rt, &mut app, "<CR>");
    let options = submit(&mut rt, &mut app);
    assert_eq!(options["model"], "small");
    assert_eq!(options["reasoning"], "high");
    assert_eq!(options["permissions"], "full");
}

#[test]
fn agent_selection_is_locked_during_a_turn() {
    let config = parse(
        r#"
        naive.keymap.set("n", "<leader>ac", function()
          naive.sessions.create({ cwd = "/c", backend = "claude" })
        end)
        naive.keymap.set("n", "<leader>ab", function() naive.sessions.set_backend("unknown") end)
        "#,
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.default_backend = config.backends.default.clone();
    app.open("/a".into());
    let session = app.current().unwrap().id;
    rt.update(&mut app, Msg::BackendOptions("codex".into(), catalog()));
    run(
        &mut rt,
        &mut app,
        Command::SetOption {
            session,
            option: "model".into(),
            value: "small".into(),
        },
    );

    let agent = window_key(&config.keymap, "gag");
    run(&mut rt, &mut app, agent.clone());
    let rows = shown(&mut rt, &mut app).rows;
    assert_eq!(rows.len(), 4);
    assert!(rows[0].contains("Antigravity"));
    assert!(rows[1].contains("Claude") && rows[2].contains("● Codex"));
    assert!(rows[3].contains("OpenCode"));
    filter(&mut rt, &mut app, "claude");
    let enter = FloatAction::Key("<CR>".into());
    let command = Command::Float(app.float().unwrap().id(), enter);
    let update = rt.update(&mut app, Msg::Command(command));
    assert!(update.persist && update.single() == Effect::Connect("claude".into(), None));
    assert_eq!(app.backend(session), "claude");
    assert!(submit(&mut rt, &mut app).is_empty());
    assert_eq!(
        app.saved_state().sessions[0].backend.as_deref(),
        Some("claude")
    );

    let run_id = app.current().unwrap().latest().unwrap().id;
    let started = Change::Started(ConversationRef {
        provider: "claude".into(),
        native_id: "saved".into(),
    });
    let event = AgentEvent::turn(run_id, started);
    rt.update(&mut app, Msg::Agent(event));
    run(&mut rt, &mut app, agent);
    assert!(
        app.float().is_none()
            && notification(&rt)
                .unwrap()
                .contains("Wait for the current turn")
    );
    app.dispatch(Command::SetBackend {
        options: Default::default(),
        remember: true,
        session,
        backend: "codex".into(),
    });
    assert_eq!(app.backend(session), "claude");

    run(&mut rt, &mut app, window_key(&config.keymap, " ab"));
    assert!(app.notice().unwrap().contains("unknown backend"));
    let open = run(&mut rt, &mut app, window_key(&config.keymap, " ac"));
    let Effect::Open(id, path) = open else {
        panic!("{open:?}")
    };
    rt.update(&mut app, Msg::Resolved(id, Ok(path)));
    assert_eq!(app.backend(app.current().unwrap().id), "claude");
    app.open("/d".into());
    assert_eq!(app.backend(app.current().unwrap().id), "codex");
}

#[test]
fn composer_shows_backend_options_without_session_status() {
    let mut rt = parse("").unwrap().runtime;
    let mut app = App::default();
    app.default_backend = "codex".into();
    app.open("/a".into());
    rt.update(&mut app, Msg::BackendOptions("codex".into(), catalog()));
    for (width, composer_width, expected) in [
        (24, 16, "WORKSPACE"),
        (50, 24, "LOW · WORKSPACE"),
        (81, 50, "Codex · LARGE · LOW · WORKSPACE"),
    ] {
        let panes = rt.compose(&mut app, width, 24);
        let pane = panes.iter().find(|p| p.input().is_some()).unwrap();
        assert_eq!(pane.bounds.width, composer_width);
        let footer = pane.input().unwrap().footer.as_ref().unwrap();
        let label: String = footer.right.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(label, expected);
        assert!(footer.left.is_empty());
    }
}

#[test]
fn transcript_verbosity_is_not_sent_to_the_backend() {
    let config = parse("").unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.default_backend = "codex".into();
    app.open("/a".into());
    rt.update(&mut app, Msg::BackendOptions("codex".into(), catalog()));
    run(&mut rt, &mut app, window_key(&config.keymap, ":"));
    filter(&mut rt, &mut app, "set verbosity=compact");
    press(&mut rt, &mut app, "<CR>");
    assert!(app.float().is_none());
    assert!(!submit(&mut rt, &mut app).contains_key("verbosity"));
}

#[test]
fn backend_verbosity_remains_independent_of_the_transcript() {
    let config = parse("").unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.default_backend = "codex".into();
    app.open("/a".into());
    let options = vec![spec(
        "verbosity",
        vec![choice("low", vec![]), choice("high", vec![])],
    )];
    rt.update(&mut app, Msg::BackendOptions("codex".into(), options));
    for setting in ["agent.verbosity=high", "verbosity=compact"] {
        run(&mut rt, &mut app, window_key(&config.keymap, ":"));
        filter(&mut rt, &mut app, &format!("set {setting}"));
        press(&mut rt, &mut app, "<CR>");
        assert!(app.float().is_none());
    }
    assert_eq!(submit(&mut rt, &mut app)["verbosity"], "high");
}

#[test]
fn slash_menu_completes_agent_commands_and_passes_them_through_on_submit() {
    let mut rt = parse("").unwrap().runtime;
    let mut app = App::default();
    app.default_backend = "codex".into();
    app.open("/a".into());
    let session = app.current().unwrap().id;
    rt.update(
        &mut app,
        Msg::BackendSignal(
            "codex".into(),
            serde_json::json!({
                "kind": "slash_commands",
                "commands": [
                    { "name": "compact", "desc": "Summarize history" }
                ]
            }),
        ),
    );
    rt.update(&mut app, Msg::Timer);
    rt.compose(&mut app, 100, 24);
    run(&mut rt, &mut app, Command::Insert);
    let set = |text: &str| Command::SetDraft {
        session,
        text: text.into(),
    };
    run(&mut rt, &mut app, set("/comp"));
    rt.compose(&mut app, 100, 24);
    let panel = app.panel();
    assert_eq!(
        run(
            &mut rt,
            &mut app,
            Command::Input(panel, naive_client::InputAction::Control('\t')),
        ),
        Effect::None
    );
    assert_eq!(app.current().unwrap().draft, "/compact");
    let Effect::Agent(Action::Submit(submission)) = run(&mut rt, &mut app, Command::Submit) else {
        panic!("expected agent slash command to pass through to the agent");
    };
    assert_eq!(submission.text, "/compact");
}

#[test]
fn command_previews_a_cold_backend_and_applies_dependent_choices_together() {
    let config = parse("").unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.default_backend = config.backends.default;
    app.open("/a".into());
    let session = app.current().unwrap().id;
    let panel = window_key(&config.keymap, ":");
    run(&mut rt, &mut app, panel.clone());
    assert_eq!(
        filter(&mut rt, &mut app, "agent claude model="),
        Effect::Connect("claude".into(), None)
    );
    rt.update(&mut app, Msg::BackendOptions("claude".into(), catalog()));
    rt.update(&mut app, Msg::Timer);
    assert!(shown(&mut rt, &mut app).rows[0].contains("large"));
    press(&mut rt, &mut app, "<Down>");
    press(&mut rt, &mut app, "<Tab>");
    assert_eq!(app.float().unwrap().text, "agent claude model=small");
    assert_eq!(app.backend(session), "codex");
    filter(
        &mut rt,
        &mut app,
        "agent claude model=small reasoning=ultra",
    );
    press(&mut rt, &mut app, "<CR>");
    assert!(app.float().is_some());
    assert_eq!(app.backend(session), "codex");
    filter(&mut rt, &mut app, "agent claude model=small reasoning=high");
    press(&mut rt, &mut app, "<CR>");
    assert_eq!(app.backend(session), "claude");
    assert_eq!(selected_options(&app), ["small", "high", "workspace"]);

    run(&mut rt, &mut app, panel.clone());
    filter(&mut rt, &mut app, "agent claude model=large");
    press(&mut rt, &mut app, "<CR>");
    assert_eq!(selected_options(&app), ["large", "low", "workspace"]);

    run(&mut rt, &mut app, panel);
    filter(
        &mut rt,
        &mut app,
        "new agent=claude, project=/work/b, model=small reasoning=high",
    );
    let Effect::Open(token, path) = press(&mut rt, &mut app, "<CR>") else {
        panic!()
    };
    assert_eq!(path, Path::new("/work/b"));
    rt.update(&mut app, Msg::Resolved(token, Ok(path)));
    assert_ne!(app.current().unwrap().id, session);
    assert_eq!(app.backend(app.current().unwrap().id), "claude");
    assert_eq!(selected_options(&app), ["small", "high", "workspace"]);
    assert_eq!(submit(&mut rt, &mut app)["reasoning"], "high");
}

#[test]
fn changed_catalog_rejects_the_whole_selection_before_switch_or_creation() {
    let config = parse("").unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.default_backend = config.backends.default;
    app.open("/a".into());
    let panel = window_key(&config.keymap, ":");
    for command in ["agent claude", "new project=/work/b agent=claude"] {
        rt.update(&mut app, Msg::BackendOptions("claude".into(), catalog()));
        run(&mut rt, &mut app, panel.clone());
        filter(
            &mut rt,
            &mut app,
            &format!("{command} model=small reasoning=high"),
        );
        let mut changed = catalog();
        changed[0].choices.pop();
        if command.starts_with("new") {
            let Effect::Open(token, path) = press(&mut rt, &mut app, "<CR>") else {
                panic!()
            };
            rt.update(&mut app, Msg::BackendOptions("claude".into(), changed));
            rt.update(&mut app, Msg::Resolved(token, Ok(path)));
        } else {
            rt.update(&mut app, Msg::BackendOptions("claude".into(), changed));
            press(&mut rt, &mut app, "<CR>");
        }
        assert_eq!(app.sessions().len(), 1);
        assert_eq!(app.backend(app.current().unwrap().id), "codex");
        assert!(app.current().unwrap().meta.options.is_empty());
        assert_eq!(app.notice(), Some("These options are no longer available"));
    }
}

#[test]
fn session_snapshots_keep_independent_options_across_catalog_changes() {
    let config = parse(
        r#"
        naive.keymap.set("n", "P", function()
          local rows = naive.sessions.list()
          assert(#rows == 3 and naive.sessions.list({ id = 2, writable = true })[1].cwd == "/b")
          assert(naive.sessions.list({ uuid = rows[2].uuid })[1].id == 2)
          assert(#naive.sessions.list({ uuid = "invalid" }) == 0)
          assert(#naive.sessions.list({ uuid = rows[2].uuid, id = 1 }) == 0)
          local active = naive.sessions.list({ active = true })
          assert(#active == 1 and active[1].active)
          assert(#naive.sessions.list({ active = true, id = active[1].id + 1 }) == 0)
          assert(#naive.sessions.list({ id = 0 }) == 0)
          assert(#naive.sessions.list({ id = 4 }) == 0)
          assert(#naive.sessions.list({ id = 2, link_prefix = "pr:" }) == 0)
          rows[1].options[1].choices[1].label = "edited"
          assert(rows[1].options[1].choices[1].label == "edited")
          local copy = {}
          for key, value in pairs(rows[2]) do copy[key] = value end
          assert(copy.options[1].choices[1].label == "LARGE")
          saved = rows[3]
        end)
    "#,
    )
    .unwrap();
    let mut rt = config.runtime;
    let mut app = App::default();
    app.default_backend = "codex".into();
    for path in ["/a", "/b", "/c"] {
        app.open(path.into());
    }
    rt.update(&mut app, Msg::BackendOptions("codex".into(), catalog()));
    run(&mut rt, &mut app, window_key(&config.keymap, "P"));
    assert_eq!(app.notice(), None);
    rt.update(&mut app, Msg::BackendOptions("codex".into(), vec![]));
    rt.lua
        .load("assert(saved.options[1].value == 'large')")
        .exec()
        .unwrap();
}

#[test]
fn acp_permissions_keep_configured_restrictions_and_prefer_session_choices() {
    let mut config = parse(
        r#"
        naive.backends.setup("*", { permissions = "full" })
        naive.backends.setup("antigravity", { permissions = "default" })
    "#,
    )
    .unwrap();
    for (provider, expected) in [("opencode", "full"), ("antigravity", "default")] {
        let mut app = App::default();
        app.default_backend = provider.into();
        app.option_defaults = config.backends.options.clone();
        app.open("/a".into());
        let id = app.current().unwrap().id;
        let mut permissions = spec(
            "permissions",
            vec![choice("default", vec![]), choice("full", vec![])],
        );
        permissions.strict = true;
        app.update(Msg::BackendOptions(provider.into(), vec![permissions]));
        assert_eq!(app.settings(id)["permissions"], expected);
        app.option_defaults
            .get_mut(provider)
            .unwrap()
            .values
            .insert("permissions".into(), "read-only".into());
        assert_eq!(app.settings(id)["permissions"], "read-only");
        run(
            &mut config.runtime,
            &mut app,
            window_key(&config.keymap, "gap"),
        );
        filter(&mut config.runtime, &mut app, "full");
        press(&mut config.runtime, &mut app, "<CR>");
        assert_eq!(submit(&mut config.runtime, &mut app)["permissions"], "full");
    }
}
