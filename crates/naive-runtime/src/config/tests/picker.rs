use super::*;

/// Open a picker over `items` with the `P` key.
fn open(items: &str, opts: &str, setup: &str) -> (Runtime, App) {
    let source = format!(
        r#"{setup}
        naive.keymap.set("n", "P", function()
          naive.ui.select({{ {items} }}, {{ {opts} }}, function(item)
            naive.notify("chose " .. tostring(item))
          end)
        end)"#
    );
    let config = parse(&source).unwrap();
    let (mut runtime, mut app) = (config.runtime, App::default());
    run(&mut runtime, &mut app, window_key(&config.keymap, "P"));
    (runtime, app)
}

fn labels(dialog: &Shown) -> Vec<&str> {
    dialog.rows.iter().map(|row| row[4..].trim()).collect()
}

#[test]
fn fuzzy_matches_rank_word_starts_and_accept_terms_in_any_order() {
    let items = r#""my-server", "docs", "src/view.rs", "servo", "Übersicht""#;
    let (mut runtime, mut app) = open(items, "", "");
    let mut search = |text| {
        filter(&mut runtime, &mut app, text);
        let dialog = shown(&mut runtime, &mut app);
        let rows: Vec<_> = dialog
            .rows
            .iter()
            .map(|row| row.trim_start_matches(['▌', ' ']))
            .collect();
        rows.join(",")
    };
    assert_eq!(search("serv"), "servo,my-server");
    assert_eq!(search("sv"), "src/view.rs,servo,my-server");
    assert_eq!(search("rs view"), "src/view.rs");
    assert_eq!(search("über"), "Übersicht");
    assert_eq!(search("zzz"), "No matches.");
    // An empty result leaves nothing to confirm.
    press(&mut runtime, &mut app, "<CR>");
    assert!(app.float().is_some() && app.notice().is_none());
}

#[test]
fn both_modes_move_through_a_list_longer_than_the_dialog() {
    let items: Vec<_> = (1..=40).map(|i| format!("\"item {i:02}\"")).collect();
    let (mut runtime, mut app) = open(&items.join(","), "", "");
    let mut at = |app: &mut App, keys: &[&str]| {
        for key in keys {
            press(&mut runtime, app, key);
        }
        let dialog = shown(&mut runtime, app);
        labels(&dialog)[dialog.selected.unwrap()].to_owned()
    };
    assert_eq!(
        at(&mut app, &["<C-n>", "<C-n>", "<C-p>", "<Down>"]),
        "item 03"
    );
    let id = app.float().unwrap().id();
    app.dispatch(Command::Float(
        id,
        FloatAction::Edit {
            text: String::new(),
            mode: Mode::Normal,
        },
    ));
    assert_eq!(at(&mut app, &["j", "j", "k"]), "item 04");
    assert_eq!(at(&mut app, &["G", "j"]), "item 40");
    assert_eq!(at(&mut app, &["<C-u>", "<C-d>"]), "item 40");
    assert_eq!(at(&mut app, &["gg", "k"]), "item 01");
    press(&mut runtime, &mut app, "G");
    press(&mut runtime, &mut app, "<CR>");
    assert_eq!(app.notice(), Some("chose item 40"));
    assert!(app.float().is_none());
}

#[test]
fn keys_layout_and_preview_can_change_from_lua() {
    let (mut runtime, mut app) = open(
        r#""one", "two""#,
        r#"
        preview = function(item) return "About " .. item end,
        keys = { i = {
          ["<C-y>"] = function(picker) naive.notify("copied " .. picker:current()) end,
          ["<C-n>"] = false,
        } },"#,
        r#"
        local picker = require("naive.ui.picker")
        picker.keys.i["<Esc>"] = "close"
        local layout = picker.layout
        picker.layout = function(ctx)
          local bounds = layout(ctx)
          assert(ctx.total == 2 and ctx.preview)
          bounds.y = 2
          return bounds
        end"#,
    );
    let view = runtime.float(&mut app, 120, 30).unwrap();
    assert_eq!(view.bounds.y, 2);
    let preview = |view: &naive_ui::FloatView| {
        view.views.iter().any(|(_, node)| {
            matches!(node, FloatNode::Text { lines, wrap: true, .. }
                if lines[0].spans[0].text == "About one")
        })
    };
    assert!(preview(&view));
    assert!(preview(&runtime.float(&mut app, 80, 30).unwrap()));
    assert!(!preview(&runtime.float(&mut app, 80, 12).unwrap()));
    let removed = naive_client::parse_keys("<C-n>").unwrap();
    assert_eq!(
        app.float().unwrap().find(&removed),
        naive_client::KeyMatch::None
    );
    press(&mut runtime, &mut app, "<C-y>");
    assert_eq!(app.notice(), Some("copied one"));
    assert!(app.float().is_some());
    press(&mut runtime, &mut app, "<Esc>");
    assert_eq!(app.notice(), Some("chose nil"));
}

#[test]
fn a_broken_dialog_closes_and_reports_the_error() {
    for (view, expected) in [
        ("error('bad render')", "bad render"),
        (
            "return { width = 9, height = 9, view = { kind = 'list' } }",
            "Unknown float view",
        ),
    ] {
        let config = parse(&format!(
            r#"naive.keymap.set("n", "P", function()
              naive.ui.float({{ render = function() {view} end }})
            end)"#
        ))
        .unwrap();
        let (mut runtime, mut app) = (config.runtime, App::default());
        run(&mut runtime, &mut app, window_key(&config.keymap, "P"));
        assert!(runtime.float(&mut app, 80, 24).is_none());
        assert!(app.float().is_none());
        assert!(app.notice().unwrap().contains(expected));
    }
}

#[test]
fn command_line_runs_lua_actions_without_a_session_and_shows_remapped_keys() {
    let config = parse(
        r#"
        naive.g.mapleader = ","
        local function greet() naive.notify("hello") end
        require("naive.commands").add("hello", greet, "Say hello")
        naive.keymap.set("n", "<leader>h", greet)
        "#,
    )
    .unwrap();
    let (mut rt, mut app) = (config.runtime, App::default());
    let panel = window_key(&config.keymap, ":");
    run(&mut rt, &mut app, panel.clone());
    filter(&mut rt, &mut app, "hello");
    let row = &shown(&mut rt, &mut app).rows[0];
    assert!(row.contains("Say hello") && row.contains(",h"));
    press(&mut rt, &mut app, "<Esc>");
    assert!(app.float().is_none() && app.notice().is_none());

    run(&mut rt, &mut app, panel);
    filter(&mut rt, &mut app, "hello");
    press(&mut rt, &mut app, "<CR>");
    assert!(app.float().is_none());
    assert_eq!(app.notice(), Some("hello"));
}

#[test]
fn command_line_prefers_exact_names_and_quits_through_the_workspace() {
    let config = parse(r#"require("naive.commands").add("s", function() end)"#).unwrap();
    let (mut rt, mut app) = (config.runtime, App::default());
    let panel = window_key(&config.keymap, ":");
    run(&mut rt, &mut app, panel);
    filter(&mut rt, &mut app, "s");
    assert_eq!(labels(&shown(&mut rt, &mut app))[0], "s");
    filter(&mut rt, &mut app, "set ");
    assert!(shown(&mut rt, &mut app).rows[0].contains("verbosity"));
    filter(&mut rt, &mut app, "set model=");
    assert!(shown(&mut rt, &mut app).rows[0].contains("Open a session"));
    filter(&mut rt, &mut app, "quit!");
    assert_eq!(press(&mut rt, &mut app, "<CR>"), Effect::None);
    filter(&mut rt, &mut app, "quit");
    assert_eq!(press(&mut rt, &mut app, "<CR>"), Effect::Quit);
    assert!(app.float().is_none());
}

#[test]
fn default_commands_survive_deleted_keys_and_show_the_current_shortcut() {
    let config = parse(
        r#"
        naive.keymap.del("n", "<leader>d")
        naive.keymap.del("n", "<leader>ws")
        naive.keymap.set("n", "gs", require("naive.windows").split_down)
        "#,
    )
    .unwrap();
    let mut app = App::default();
    let mut rt = config.runtime;
    run(&mut rt, &mut app, window_key(&config.keymap, ":"));
    filter(&mut rt, &mut app, "split");
    let row = &shown(&mut rt, &mut app).rows[0];
    assert!(row.ends_with("Split down  gs"), "{row}");
    filter(&mut rt, &mut app, "settle");
    let row = &shown(&mut rt, &mut app).rows[0];
    assert!(row.ends_with("Settle session"), "{row}");
    press(&mut rt, &mut app, "<CR>");
    assert_eq!(app.notice(), Some("Open a session first"));
}

#[test]
fn command_descriptions_fill_missing_key_labels_in_either_order() {
    let config = parse(
        r#"
        local function check() end
        naive.keymap.set("n", "gc", check)
        naive.commands.add("check", check, { desc = "Check project" })
        naive.keymap.set("n", "gx", check, { desc = "My label" })
        assert(naive.commands == require("naive.commands"))
        "#,
    )
    .unwrap();
    let labels: std::collections::HashMap<_, _> = config.keymap.continuations("g").collect();
    assert_eq!(labels["c"], Some("Check project"));
    assert_eq!(labels["x"], Some("My label"));
}
