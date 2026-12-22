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
