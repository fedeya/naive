use super::*;
use naive_client::{
    App, Binding, Command, Effect, FloatAction, Mode, Msg, PendingKeys, ProcessEvent,
    ProcessRequest, ProcessResult,
};
use naive_ui::{FloatNode, Workspace};

fn notification(runtime: &Runtime) -> Option<String> {
    runtime
        .lua
        .load("return require('naive.notifications').latest()")
        .eval()
        .unwrap()
}

#[test]
fn image_rows_project_each_readers_cell_into_the_drawn_strips() {
    let mut runtime = parse(
        r#"
        local ui = naive.ui
        local image = { width = 400, height = 400, columns = 1, rows = 2, rgba = "/wAA/wAA//8=" }
        local portrait = { width = 1, height = 8, columns = 1, rows = 1, rgba = "/wAA/w==" }
        local fit = ui.image_rows(portrait, 40, 9)
        assert(#fit == 9 and fit[1].width == 2)
        assert(#ui.image_rows(portrait,2,9) == 8)
        local slot = {id="photo", width=2, height=9, row=9, column=3}
        local exact = ui.image_rows(portrait, slot, { width=10, height=20 })
        assert(#exact == 9 and exact[9].width == 2 and exact[9].pixels)
        assert(#ui.image_rows(portrait,slot) == 9)
        for _, width in ipairs{0, 1.2, 1001} do
          assert(not pcall(ui.image_rows,portrait,{width=width,height=9}))
        end
        local function reader(key, strips)
          local b=naive.buffers.get_or_create(naive.resources.create{render=function()end},key)
          return ui.document{key=key,buffer=b,prepare=function()
            local items={}
            for i=1,#strips do items[i]={id=tostring(i),lines={{id="row",text=""}}} end
            b:replace(items)
          end,decorate=function(pos) return strips[tonumber(pos.item)] end}
        end
        ui.root(function()
          return ui.row {
            reader("native", ui.image_rows(image, 39, 10, { width = 10, height = 24 })),
            reader("text", ui.image_rows(image, 39, 10)),
          }
        end)
        "#,
    )
    .unwrap()
    .runtime;
    let mut app = App::default();
    runtime.set_cell(Some((9, 18)));
    let panes = runtime.compose(&mut app, 78, 10);
    assert_eq!(panes.len(), 2);
    for (pane, (cell, width)) in panes.iter().zip([((10, 24), 24), ((1, 2), 20)]) {
        let lines = &pane.document().unwrap().rows;
        assert_eq!(lines.len(), 10);
        for (index, line) in lines.iter().enumerate() {
            let (column, strip) = &line.line.graphics[0];
            assert_eq!(*column, 0);
            assert_eq!(strip.cell, cell);
            assert_eq!(strip.cells.len(), width);
            assert_eq!((strip.index, strip.count), (index as u16, 10));
        }
    }
}

#[test]
fn invalid_theme_values_fail_before_entering_the_workspace() {
    for setting in [
        r##"naive.colorscheme("naive", { overrides = { accent = { fg = "#12abzz" } } })"##,
        r#"naive.ui.highlight.defaults { insert = { fg = "missing" } }"#,
        "naive.transcript.blocks.prompt.padding = -1",
        "naive.transcript.blocks.message.top = 256",
        "naive.transcript.spinner.interval = 0",
        "naive.transcript.spinner.frames = {}",
    ] {
        assert!(parse(setting).is_err(), "{setting}");
    }
}

#[test]
fn changing_highlights_swaps_complete_snapshots_and_preserves_layout() {
    let runtime = parse("naive.transcript.gutter = 3").unwrap().runtime;
    let before = runtime.theme();
    runtime
        .lua
        .load("naive.colorscheme('paper')")
        .exec()
        .unwrap();
    let light = runtime.theme();
    assert_eq!(
        runtime
            .lua
            .load("return naive.transcript.gutter")
            .eval::<u16>()
            .unwrap(),
        3
    );
    assert_eq!(light.styles["base"].bg, Some([255; 3]));
    assert_eq!(before.styles["base"].bg, Some([22, 21, 29]));
    assert!(light.styles["markdown.link"].underline);
    assert!(
        runtime
            .lua
            .load("naive.colorscheme('naive', { overrides = { text = { fg = 'bad' } } })")
            .exec()
            .is_err()
    );
    assert!(std::rc::Rc::ptr_eq(&light, &runtime.theme()));
}

#[test]
fn inactive_dimming_accepts_zero_and_rejects_invalid_strengths() {
    for dim in [0.0, 0.25, 1.0] {
        let config = parse(&format!("naive.g.inactive_dim = {dim}")).unwrap();
        assert_eq!(config.appearance.inactive_dim, dim);
    }
    for value in ["-0.1", "1.1", "0/0", "false"] {
        assert!(parse(&format!("naive.g.inactive_dim = {value}")).is_err());
    }
}

#[test]
fn missing_init_keeps_defaults_and_lua_can_remap_them() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    let mut pending = PendingKeys::default();
    let defaults = Source::Default(file.clone()).load().unwrap();
    assert_eq!(defaults.keymap.prefix, Some('a'));
    assert!(defaults.keymap.insert_mapping("j").is_none());
    assert_eq!(
        parse(r#"naive.g.prefix = "<C-g>""#).unwrap().keymap.prefix,
        Some('g')
    );
    assert_eq!(parse("naive.g.prefix = nil").unwrap().keymap.prefix, None);
    assert!(defaults.titles);
    assert!(!parse("naive.g.titles = false").unwrap().titles);
    let defaults = defaults.keymap;
    assert!(matches!(defaults.control('^'), Some(Binding::Callback(_))));
    assert_eq!(pending.push(&defaults, ' '), None);
    assert!(matches!(
        pending.push(&defaults, 'n'),
        Some(Binding::Callback(_))
    ));
    pending.start_global(&defaults);
    assert!(matches!(
        pending.push(&defaults, 'p'),
        Some(Binding::Callback(_))
    ));
    fs::write(
        &file,
        r#"
        naive.keymap.del("n", "<prefix>p")
        naive.keymap.set("n", "<leader>f", naive.panels.normal)
        naive.keymap.del("n", "<leader>n")
        naive.keymap.set("n", "<leader>c", "<Cmd>quit<CR>")
        naive.g.mapleader = ","
    "#,
    )
    .unwrap();
    let mut config = load_file(&file).unwrap();
    let map = config.keymap;
    let mut app = App::default();
    for ch in " p,p,n".chars() {
        assert_eq!(pending.push(&map, ch), None);
    }
    assert_eq!(pending.push(&map, ','), None);
    let Some(Binding::Callback(quit_id)) = pending.push(&map, 'c') else {
        panic!("expected quit callback")
    };
    assert_eq!(map.hint(Binding::Callback(quit_id)), Some(",c"));
    assert_eq!(
        run(&mut config.runtime, &mut app, Command::Callback(quit_id)),
        Effect::Quit
    );
    assert_eq!(pending.push(&map, ','), None);
    let Some(Binding::Callback(normal_id)) = pending.push(&map, 'f') else {
        panic!("expected normal callback")
    };
    assert_eq!(map.hint(Binding::Callback(normal_id)), Some(",f"));
    assert!(matches!(map.control('^'), Some(Binding::Callback(_))));
}

#[test]
fn text_expressions_leave_workspace_bindings_to_their_own_modes() {
    let config = parse(
        r#"
        local map = naive.keymap.set
        map("n", "j", function() error("superseded") end)
        map("n", "j", function(ctx) return ctx.count_given and "j" or "gj" end, {expr = true})
        map("n", "K", function() end)
        map("n", "k", function() error("superseded") end)
        map("n", "k", naive.motions.up)
        map({"n","t"}, "<C-e>", "<Cmd>custom<CR>")
        naive.commands.add("custom", function() end)
        map("t", "<C-g>", function() return function() naive.panels.focus("left") end end, {expr = true})
    "#,
    )
    .unwrap();
    let map = config.keymap;
    let mut pending = PendingKeys::default();
    assert!(matches!(
        pending.push(&map, 'j'),
        Some(Binding::Callback(_))
    ));
    assert!(matches!(
        pending.push(&map, 'k'),
        Some(Binding::Callback(_))
    ));
    assert!(matches!(map.control('e'), Some(Binding::Callback(_))));
    assert!(matches!(
        map.terminal_match(&["<C-e>".into()]).1,
        Some(Binding::Callback(_))
    ));
    assert!(matches!(
        pending.push(&map, 'K'),
        Some(Binding::Callback(_))
    ));
    assert!(matches!(
        map.terminal_match(&["<C-g>".into()]).1,
        Some(Binding::Expression(_))
    ));
}

#[test]
fn removed_draft_scope_option_is_rejected() {
    let err = parse(
        r#"
        naive.keymap.set("x", "J", function() return 1, 1 end, { scope = "draft" })
        "#,
    )
    .err()
    .expect("scope option must be rejected");
    assert!(err.to_string().contains("opts.scope"));
}

#[test]
fn prefix_edits_are_independent_and_use_the_final_settings() {
    let mut config = parse(
        r#"
        naive.keymap.set("n", "<prefix>n", naive.panels.normal)
        naive.keymap.del("n", "<prefix>p")
        naive.keymap.set("n", "<leader>na", "<Cmd>quit<CR>")
        naive.g.mapleader = "界"
        naive.g.prefix = "<C-g>"
    "#,
    )
    .unwrap();
    let map = config.keymap;
    let mut keys = PendingKeys::default();
    let mut app = App::default();
    assert_eq!(keys.push(&map, '界'), None);
    assert_eq!(keys.push(&map, 'n'), None);
    let Some(Binding::Callback(quit_id)) = keys.push(&map, 'a') else {
        panic!("expected quit callback")
    };
    assert_eq!(
        run(&mut config.runtime, &mut app, Command::Callback(quit_id)),
        Effect::Quit
    );
    keys.start_global(&map);
    let Some(Binding::Callback(normal_id)) = keys.push(&map, 'n') else {
        panic!("expected normal callback")
    };
    assert_eq!(map.hint(Binding::Callback(normal_id)), Some("Ctrl-g n"));
    assert!(!keys.is_global());
    keys.start_global(&map);
    assert_eq!(keys.push(&map, 'p'), None);
    assert!(keys.prefix().is_empty());
    assert_eq!(keys.push(&map, '界'), None);
    assert_eq!(keys.push(&map, 'p'), None);
    keys.start_global(&map);
    assert!(matches!(keys.push(&map, '界'), Some(Binding::Callback(_))));

    let disabled = parse(
        r#"
        naive.g.prefix = nil
    "#,
    )
    .unwrap()
    .keymap;
    assert_eq!(disabled.continuations(" ", true).count(), 0);
}

#[test]
fn control_chord_sequences_and_leader_toggle_preserve_user_overrides() {
    let raw = Keymap::default();
    let mut raw_keys = PendingKeys::default();
    assert_eq!(raw_keys.push(&raw, 'x'), None);
    assert_eq!(raw_keys.push(&raw, ' '), None);
    assert_eq!(raw_keys.push(&raw, ' '), None);

    let config = parse(
        r#"
        naive.keymap.set("n", "<leader>k", function() end, { desc = "Custom" })
        naive.keymap.set("n", "<leader>n", function() end, { desc = "Custom new" })
        naive.keymap.set("n", "H", function() end)
        naive.keymap.del("n", "H")
        require("naive.defaults").setup { leader = false }
    "#,
    )
    .unwrap();
    let map = config.keymap;
    let mut pending = PendingKeys::default();
    assert_eq!(pending.push(&map, ' '), None);
    assert!(matches!(
        pending.push(&map, 'n'),
        Some(Binding::Callback(_))
    ));
    assert_eq!(pending.push(&map, ' '), None);
    assert_eq!(pending.push(&map, 'r'), None);
    assert_eq!(pending.push(&map, ' '), None);
    assert_eq!(pending.push(&map, ' '), None);
    assert_eq!(pending.push(&map, ' '), None);
    assert!(matches!(
        pending.push(&map, 'k'),
        Some(Binding::Callback(_))
    ));
    assert_eq!(pending.push(&map, 'H'), None);
    assert!(matches!(map.control('^'), Some(Binding::Callback(_))));
    assert_eq!(pending.push_control(&map, 'w'), None);
    assert_eq!(pending.prefix(), "<C-w>");
    assert!(matches!(
        pending.push(&map, 'v'),
        Some(Binding::Callback(_))
    ));
    assert!(
        map.continuations("<C-w>", false)
            .any(|(keys, desc)| keys == "v" && desc == Some("Split right"))
    );
}

#[test]
fn lua_can_use_arbitrary_normal_sequences_without_a_leader() {
    let map = parse(
        r#"
        naive.keymap.set("n", "gpp", naive.panels.normal)
        naive.keymap.set("n", "q", naive.sessions.alternate)
    "#,
    )
    .unwrap()
    .keymap;
    let mut pending = PendingKeys::default();
    assert_eq!(pending.push(&map, 'g'), None);
    assert_eq!(pending.push(&map, 'p'), None);
    assert!(matches!(
        pending.push(&map, 'p'),
        Some(Binding::Callback(_))
    ));
    assert!(matches!(
        pending.push(&map, 'q'),
        Some(Binding::Callback(_))
    ));
}

#[test]
fn panel_bindings_accept_control_chords_and_normal_sequences() {
    let map = parse(
        r#"
        naive.keymap.del("n", "<C-h>")
        naive.keymap.set("n", "<C-b>", function() naive.panels.focus("left") end)
        naive.keymap.set("n", "<leader>r", function() naive.panels.focus("right") end)
    "#,
    )
    .unwrap()
    .keymap;
    assert_eq!(map.control('h'), None);
    let Some(left) = map.control('b') else {
        panic!("expected left callback")
    };
    assert_eq!(map.hint(left), Some("Ctrl-b"));
    let mut keys = PendingKeys::default();
    assert_eq!(keys.push(&map, ' '), None);
    assert!(matches!(keys.push(&map, 'r'), Some(Binding::Callback(_))));
}

#[test]
fn terminal_mappings_start_with_special_keys_and_leave_normal_mode_alone() {
    let map = parse(
        r#"
        local function right() naive.panels.focus("right") end
        local function left() naive.panels.focus("left") end
        naive.keymap.set({"n", "t"}, "<C-r>", right)
        naive.keymap.del("t", "<C-h>")
        naive.keymap.set("t", "<C-b>", left)
    "#,
    )
    .unwrap()
    .keymap;
    assert!(matches!(
        map.terminal_match(&["<C-r>".into()]).1,
        Some(Binding::Callback(_))
    ));
    assert!(matches!(map.control('r'), Some(Binding::Callback(_))));
    assert_eq!(map.terminal_match(&["<C-h>".into()]).1, None);
    assert!(matches!(
        map.terminal_match(&["<C-b>".into()]).1,
        Some(Binding::Callback(_))
    ));
    assert!(matches!(map.control('b'), Some(Binding::Callback(_))));
    assert!(parse(r#"naive.keymap.set("t", "jk", "<Cmd>quit<CR>")"#).is_err());
    let err = parse(r#"naive.keymap.set("t", "<C-b>", "dw")"#)
        .err()
        .unwrap();
    assert!(err.to_string().contains("<Cmd>command<CR>"), "{err}");
}

#[test]
fn evaluated_lua_can_install_and_remove_insert_callbacks() {
    use naive_client::InsertAction;
    let config = parse("").unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    app.keymap = config.keymap;
    for code in [
        r#"naive.keymap.set("i", "jk", function() naive.keymap.del("i", "jk") end)"#,
        r#"naive.keymap.set("n", "P", "<Cmd>quit<CR>")"#,
    ] {
        runtime
            .run_action(&mut app, "naive.eval", "run", code)
            .unwrap();
    }
    let Some(("", InsertAction::Run(Binding::Callback(id)))) = app.keymap.insert_mapping("jk")
    else {
        panic!("missing insert callback")
    };
    run(&mut runtime, &mut app, Command::Callback(id));
    assert_eq!(app.keymap.insert_mapping("jk"), None);
}

#[test]
fn failed_actions_and_invalid_batches_preserve_live_bindings() {
    let config = parse(
        r#"
        naive.keymap.set("n", "q", "<Cmd>quit<CR>")
        naive.keymap.set("n", "P", function()
          naive.keymap.del("n", "q")
          naive.keymap.set("n", "P", function() end)
          naive.keymap.set("n", "<C-m>", "<Cmd>quit<CR>")
        end)
        naive.keymap.set("n", "Y", function()
          naive.keymap.del("n", "q")
          error("load failed")
        end)
        "#,
    )
    .unwrap();
    let mut runtime = config.runtime;
    let mut app = App::default();
    app.keymap = config.keymap;
    let original = window_key(&app.keymap, "P");
    let original_q = window_key(&app.keymap, "q");
    for (key, message) in [("P", "reserved"), ("Y", "load failed")] {
        let command = window_key(&app.keymap, key);
        run(&mut runtime, &mut app, command);
        assert!(app.notice().unwrap().contains(message));
        assert_eq!(window_key(&app.keymap, "q"), original_q);
        assert_eq!(window_key(&app.keymap, "P"), original);
    }
}

#[test]
fn a_lua_edit_to_an_inactive_session_is_saved() {
    let mut runtime = parse("").unwrap().runtime;
    let mut app = App::default();
    app.open("/one".into());
    app.open("/two".into());
    let mut tracker = naive_client::SaveTracker::new(&app);
    let (update, _) = runtime
        .run_action(
            &mut app,
            "naive.eval",
            "run",
            "naive.sessions.set_link(1, 'issue', 'open')",
        )
        .unwrap();
    assert!(update.persist);
    assert_eq!(app.current().unwrap().id, app.sessions()[1].id);
    assert_eq!(
        tracker.changes(&app).sessions[&0]
            .1
            .record
            .as_ref()
            .unwrap()
            .meta
            .links["issue"],
        "open"
    );
    assert!(!runtime.update(&mut app, Msg::Wake).persist);
}

#[test]
fn bad_config_reports_the_init_file_before_raw_mode() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    for bad in [
        r#"naive.g.mapleader = """#,
        r#"naive.g.mapleader = "xx""#,
        r#"naive.g.default_tab = "foo""#,
        r#"naive.g.prefix = "a""#,
        r#"naive.g.prefix = "<C-i>""#,
        r#"naive.g.prefix = "<C-c>""#,
        r#"naive.g.prefix = "<C-m>""#,
        r#"naive.keymap.set("n", "<prefix>", "<Cmd>quit<CR>")"#,
        r#"naive.keymap.set("n", "a<prefix>b", "<Cmd>quit<CR>")"#,
        r#"naive.keymap.set("n", "<prefix><prefix>", "<Cmd>quit<CR>")"#,
        r#"naive.keymap.set("n", "<prefix><C-x>", "<Cmd>quit<CR>")"#,
        r#"naive.keymap.set("n", "<prefix><Tab>", "<Cmd>quit<CR>")"#,
        r#"naive.keymap.set("n", "p", "<Cmd>bad")"#,
        r#"naive.keymap.set("i", "p", "projects.pick")"#,
        r#"naive.keymap.set("i", "<C-m>", "<Esc>")"#,
        r#"naive.keymap.set("i", "", "<Esc>")"#,
        r#"naive.g.insert_timeout = -1"#,
        r#"naive.g.titles = "yes""#,
        "not valid lua",
    ] {
        fs::write(&file, bad).unwrap();
        let e = load_file(&file).err().expect("configuration must fail");
        assert!(e.to_string().contains("init.lua"));
    }
}

impl crate::Update {
    fn single(mut self) -> Effect {
        assert!(self.effects.len() <= 1, "{:?}", self.effects);
        self.effects.pop().unwrap_or(Effect::None)
    }
}

fn lua_action(runtime: &mut Runtime, app: &mut App, code: &str) -> Effect {
    runtime
        .run_action(app, "naive.eval", "run", code)
        .unwrap()
        .0
        .single()
}

fn run(runtime: &mut Runtime, app: &mut App, cmd: Command) -> Effect {
    runtime.update(app, Msg::Command(cmd)).single()
}

/// Press a key that the dialog maps, such as `<CR>`.
fn press(runtime: &mut Runtime, app: &mut App, key: &str) -> Effect {
    let float = app.float().expect("an open dialog");
    let keys = naive_client::parse_keys(key).unwrap();
    assert_eq!(float.find(&keys), naive_client::KeyMatch::Complete, "{key}");
    let id = float.id();
    run(
        runtime,
        app,
        Command::Float(id, FloatAction::Key(keys.concat())),
    )
}

fn filter(runtime: &mut Runtime, app: &mut App, text: &str) -> Effect {
    let float = app.float().expect("an open dialog");
    let action = FloatAction::Edit {
        text: text.into(),
        mode: float.mode,
    };
    run(runtime, app, Command::Float(float.id(), action))
}

fn click_command(
    runtime: &mut Runtime,
    app: &mut App,
    (width, height): (u16, u16),
    row: usize,
) -> Option<Command> {
    let view = runtime.float(app, width, height)?;
    let view = view.views.iter().position(|(_, node)| {
        matches!(node, FloatNode::Text { clickable: true, lines, .. } if row < lines.len())
    })?;
    Some(Command::Float(
        app.float()?.id(),
        FloatAction::Click { view, row },
    ))
}

fn click(runtime: &mut Runtime, app: &mut App, row: usize) -> Effect {
    let command = click_command(runtime, app, (110, 30), row).expect("a clickable dialog row");
    run(runtime, app, command)
}

/// Finish the bundled project sources: what zoxide prints, then the search roots.
fn discovered(
    runtime: &mut Runtime,
    app: &mut App,
    id: u64,
    zoxide: &str,
    roots: &[&str],
) -> crate::Update {
    for request in runtime.process_requests() {
        let ProcessRequest::Start(process, spec) = request else {
            panic!()
        };
        assert_eq!(spec.argv, ["zoxide", "query", "--list"]);
        let result = ProcessResult {
            stdout: zoxide.into(),
            ..Default::default()
        };
        let exit = Msg::Process(process, ProcessEvent::Exited(result));
        assert_eq!(runtime.update(app, exit).single(), Effect::None);
    }
    let roots = roots.iter().map(Into::into).collect();
    runtime.update(app, Msg::Discovered(id, roots))
}

struct Shown {
    title: String,
    rows: Vec<String>,
    selected: Option<usize>,
}

/// What the picker displays on a large screen.
fn shown(runtime: &mut Runtime, app: &mut App) -> Shown {
    let view = runtime.float(app, 110, 30).expect("an open dialog");
    dialog_contents(&view)
}

fn dialog_contents(view: &naive_ui::FloatView) -> Shown {
    let join = |spans: &[naive_ui::Span]| spans.iter().map(|s| s.text.as_str()).collect::<String>();
    let mut result = Shown {
        title: String::new(),
        rows: vec![],
        selected: None,
    };
    for (_, node) in &view.views {
        match node {
            FloatNode::Frame { title, .. } if result.title.is_empty() => result.title = join(title),
            FloatNode::Text {
                lines,
                clickable: true,
                ..
            } => {
                result.selected = lines.iter().position(|line| line.background.is_some());
                result.rows = lines.iter().map(|line| join(&line.spans)).collect();
            }
            _ => {}
        }
    }
    result
}

#[test]
fn replacement_selector_from_config_module_handles_both_stock_actions() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("lua")).unwrap();
    fs::write(
        dir.path().join("lua/my_picker.lua"),
        r#"
        return function(source, opts, choose)
          assert(type(source) == (opts.action == "switch" and "table" or "function"))
          local ui, query = require("naive.ui"), ""
          naive.ui.float({
            render = function(ctx)
              assert(ctx.mode == "insert" and ctx.text == query)
              return { width = 30, height = 5, view = ui.frame {
                ui.column { ui.field {}, ui.text({ "Go " .. query }, { on_click = print }) },
                title = "My " .. opts.action,
              } }
            end,
            on_change = function(text) query = text end,
            keys = { i = { ["<cr>"] = function() choose(opts.action == "switch" and source[1] or { path = "/custom" }) end } },
          })
        end
    "#,
    )
    .unwrap();
    let init = dir.path().join("init.lua");
    fs::write(&init, r#"naive.ui.select = require("my_picker")"#).unwrap();
    let mut runtime = load_file(&init).unwrap().runtime;
    let mut app = App::default();
    let id = 1;
    for (command, prompt, mode) in [
        ("new", "My create", Mode::Insert),
        ("projects", "My switch", Mode::Normal),
    ] {
        let code = format!("naive.commands.exec('{command}')");
        assert_eq!(lua_action(&mut runtime, &mut app, &code), Effect::None);
        filter(&mut runtime, &mut app, "now");
        let dialog = shown(&mut runtime, &mut app);
        assert_eq!(
            (dialog.title.as_str(), &*dialog.rows[0]),
            (prompt, "Go now")
        );
        let effect = press(&mut runtime, &mut app, "<CR>");
        if mode == Mode::Insert {
            assert_eq!(effect, Effect::Open(id, "/custom".into()));
            let update = runtime.update(&mut app, Msg::Resolved(id, Ok("/custom".into())));
            assert!(update.persist);
        } else {
            assert!(app.float().is_none());
        }
        assert_eq!(app.mode(), mode);
        assert_eq!(app.sessions().len(), id as usize);
    }
}

#[test]
fn project_discovery_keeps_open_projects_first_and_preserves_distinct_paths() {
    let mut runtime = parse("").unwrap().runtime;
    let mut app = App::default();
    app.open("/z/app".into());
    assert_eq!(
        run(&mut runtime, &mut app, Command::NewSession),
        Effect::Discover(1)
    );
    let paths = ["/z/app", "/a/Beta", "/a/app", "/c/alpha", "/a/app"];
    discovered(&mut runtime, &mut app, 1, "", &paths);
    let rows = shown(&mut runtime, &mut app).rows;
    let rows: Vec<_> = rows.iter().filter(|r| !r.contains("No project")).collect();
    for (row, path) in rows.iter().zip(["/z/app", "/c/alpha", "/a/app", "/a/Beta"]) {
        assert!(row.ends_with(path), "{row}");
    }
    assert!(rows.len() == 4 && rows[0].contains('●') && !rows[2].contains('●'));
    filter(&mut runtime, &mut app, "APP");
    assert_eq!(shown(&mut runtime, &mut app).rows.len(), 2);
    assert_eq!(
        click(&mut runtime, &mut app, 1),
        Effect::Open(2, "/a/app".into())
    );
}

#[test]
fn explicit_paths_can_open_before_discovery_and_retry_after_failure() {
    let mut runtime = parse("").unwrap().runtime;
    let mut app = App::default();
    assert_eq!(
        run(&mut runtime, &mut app, Command::NewSession),
        Effect::Discover(1)
    );
    filter(&mut runtime, &mut app, "~/pro/app");
    assert_eq!(
        press(&mut runtime, &mut app, "<CR>"),
        Effect::Open(2, "~/pro/app".into())
    );
    discovered(&mut runtime, &mut app, 1, "", &["/other"]);
    runtime.update(&mut app, Msg::Resolved(2, Err("missing".into())));
    assert!(app.notice().unwrap().contains("missing"));
    assert_eq!(app.float().unwrap().text, "~/pro/app");
    assert!(shown(&mut runtime, &mut app).rows[0].ends_with("~/pro/app"));
    filter(&mut runtime, &mut app, "./app");
    assert_eq!(
        press(&mut runtime, &mut app, "<CR>"),
        Effect::Open(3, "./app".into())
    );
    press(&mut runtime, &mut app, "<C-c>");
    assert!(
        !runtime
            .update(&mut app, Msg::Resolved(3, Ok("/app".into())))
            .redraw
    );
    assert!(app.current().is_none());
}

#[test]
fn enter_before_discovery_uses_only_the_matching_live_picker() {
    let mut runtime = parse("").unwrap().runtime;
    let mut app = App::default();
    run(&mut runtime, &mut app, Command::NewSession);
    press(&mut runtime, &mut app, "<CR>");
    press(&mut runtime, &mut app, "<C-c>");
    let first = runtime.process_requests();
    run(&mut runtime, &mut app, Command::NewSession);
    assert_eq!(first.len(), 1);
    filter(&mut runtime, &mut app, "ñ");
    press(&mut runtime, &mut app, "<CR>");
    assert!(
        !runtime
            .update(&mut app, Msg::Discovered(1, vec!["/old".into()]))
            .redraw
    );
    let update = discovered(&mut runtime, &mut app, 2, "", &["/a", "/Ñ"]);
    assert_eq!(update.single(), Effect::Open(3, "/Ñ".into()));
    runtime.update(&mut app, Msg::Resolved(3, Ok("/Ñ".into())));
    assert_eq!(app.mode(), Mode::Insert);
}

#[test]
fn lua_errors_do_not_apply_pending_opens_or_break_the_next_callback() {
    let mut config = parse(
        r#"
        local n = 0
        naive.keymap.set("n", "<C-b>", function()
          n = n + 1
          if n == 1 then
            naive.projects.open("/never")
            error("bad plugin")
          end
          recovered = true
          naive.notify("recovered")
        end)
    "#,
    )
    .unwrap();
    let Some(Binding::Callback(id)) = config.keymap.control('b') else {
        panic!()
    };
    let mut app = App::default();
    let runtime = &mut config.runtime;
    assert_eq!(run(runtime, &mut app, Command::Callback(id)), Effect::None);
    assert!(app.notice().unwrap().contains("bad plugin"));
    run(runtime, &mut app, Command::Callback(id));
    assert_eq!(notification(runtime).as_deref(), Some("recovered"));
    assert!(runtime.lua.globals().get::<bool>("recovered").unwrap());
}

#[test]
fn a_plain_discovery_can_open_a_selector_with_its_results() {
    let mut config = parse(
        r#"
        naive.keymap.set("n", "f", function()
          naive.projects.list(function(projects)
            naive.ui.select(projects, {
              format_item = function(p) return p.name end,
            }, function(p) naive.notify(p and p.path or "cancel") end)
          end)
        end)
    "#,
    )
    .unwrap();
    let Some(Binding::Callback(id)) = PendingKeys::default().push(&config.keymap, 'f') else {
        panic!()
    };
    let mut app = App::default();
    let runtime = &mut config.runtime;
    assert_eq!(
        run(runtime, &mut app, Command::Callback(id)),
        Effect::Discover(1)
    );
    discovered(runtime, &mut app, 1, "", &["/alpha", "/beta"]);
    filter(runtime, &mut app, "bt");
    press(runtime, &mut app, "<CR>");
    assert_eq!(notification(runtime).as_deref(), Some("/beta"));
    assert!(app.float().is_none());
}

fn leader_callback(map: &Keymap, ch: char) -> Command {
    let mut keys = PendingKeys::default();
    assert!(keys.push(map, ' ').is_none());
    let Some(Binding::Callback(id)) = keys.push(map, ch) else {
        panic!("expected a Lua callback")
    };
    Command::Callback(id)
}

/// The project's Neovim listens on a private socket, so links can reach it.
fn assert_editor(spec: &naive_client::TerminalSpec) {
    let [program, listen, socket, path] = &spec.argv[..] else {
        panic!("{:?}", spec.argv)
    };
    assert_eq!([program, listen, path], ["nvim", "--listen", "."]);
    assert!(socket.starts_with('/') && socket.len() < 100, "{socket}");
}

#[test]
fn terminal_shortcuts_preserve_the_agent_draft_and_reuse_live_processes() {
    let mut config = parse("").unwrap();
    let mut app = App::default();
    app.open("/project".into());
    app.dispatch(Command::Insert);
    app.dispatch(Command::SetDraft {
        session: app.current().unwrap().id,
        text: "unsent".into(),
    });
    app.dispatch(Command::Normal);
    let state = app.saved_state();
    for (id, key) in [(1, 't'), (2, 'e')] {
        let action = leader_callback(&config.keymap, key);
        assert_eq!(
            run(&mut config.runtime, &mut app, action),
            Effect::Open(id, "/project".into())
        );
        let result = config
            .runtime
            .update(&mut app, Msg::Resolved(id, Ok("/project".into())));
        assert!(!result.persist);
        let Effect::Terminal(spec, naive_client::TerminalPlacement::Reuse) = result.single() else {
            panic!()
        };
        if key == 't' {
            assert!(spec.argv.is_empty());
        } else {
            assert_editor(&spec);
        }
        app.show_terminal(spec, naive_client::TerminalPlacement::Reuse)
            .unwrap();
        lua_action(&mut config.runtime, &mut app, "naive.terminals.toggle()");
    }
    assert_eq!(app.terminals().len(), 2);
    let action = window_key(&config.keymap, "<prefix>o");
    assert_eq!(run(&mut config.runtime, &mut app, action), Effect::None);
    assert_eq!(shown(&mut config.runtime, &mut app).rows.len(), 2);
    let shell = app.terminals()[1].spec.clone();
    let resume = naive_client::TerminalPlacement::Resume(app.terminals()[1].resource, None);
    assert_eq!(
        click(&mut config.runtime, &mut app, 1),
        Effect::Terminal(shell.clone(), resume)
    );
    app.show_terminal(shell.clone(), resume).unwrap();
    assert_eq!(app.terminals().len(), 2);
    config.runtime.compose(&mut app, 120, 32);
    assert_eq!(app.focused_terminal().map(|t| &t.spec), Some(&shell));
    app.terminal_exited(app.terminals()[0].resource);
    assert!(app.focused_terminal().is_none());
    assert_eq!(app.saved_state(), state);
}

#[test]
fn terminal_picker_never_offers_directories_or_starts_programs() {
    let mut config = parse("").unwrap();
    let mut app = App::default();
    let action = window_key(&config.keymap, "<prefix>o");
    assert_eq!(run(&mut config.runtime, &mut app, action), Effect::None);
    assert_eq!(
        notification(&config.runtime).as_deref(),
        Some("No running terminals")
    );
    assert!(app.float().is_none());
}

#[test]
fn invalid_default_backend_is_a_configuration_error() {
    assert!(parse("naive.g.backend = 'missing'").is_err());
    assert!(parse("naive.backends.register('bad name', 'example')").is_err());
    assert_eq!(parse("").unwrap().backends.default, "codex");
}

#[tokio::test]
async fn custom_provider_runs_outside_ui_and_owns_its_history_after_default_changes() {
    use naive_backend::{Event, Host};
    use naive_client::{Change, Outcome, Status};
    use tokio::time::{Duration, timeout};

    let dir = tempfile::tempdir().unwrap();
    let init = dir.path().join("init.lua");
    fs::create_dir(dir.path().join("lua")).unwrap();
    fs::write(
        &init,
        r#"
        ui_only = true
        naive.backends.register("localtest", "example")
        naive.g.backend = "localtest"
    "#,
    )
    .unwrap();
    fs::write(
        dir.path().join("lua/example.lua"),
        r#"
        assert(ui_only == nil)
        return {
          capabilities = { history = true },
          connect = function()
            return {
              submit = function(run, prompt, cwd, native_id)
                assert(cwd == "/project" and native_id == nil)
                run:started("saved")
                run:final("reply", prompt:upper())
                run:finish("completed")
              end,
              history = function(id, done)
                assert(id == "saved")
                done({{
                  prompt = "original", status = "completed",
                  items = { { id = "id", kind = "message", status = "completed", text = "restored" } },
                }})
              end,
            }
          end,
        }
    "#,
    )
    .unwrap();

    let config = load_file(&init).unwrap();
    let mut app = App::default();
    app.default_backend = config.backends.default.clone();
    let (mut host, mut events) = Host::new(config.backends);
    app.open("/project".into());
    let session = app.current().unwrap().id;
    app.dispatch(Command::SetDraft {
        session,
        text: "original".into(),
    });
    let Effect::Agent(action) = app.dispatch(Command::Submit) else {
        panic!()
    };
    host.send(app.backend(action.session()), action).unwrap();
    async fn recv(events: &mut tokio::sync::mpsc::Receiver<Event>) -> Event {
        timeout(Duration::from_secs(3), events.recv())
            .await
            .unwrap()
            .unwrap()
    }
    loop {
        match recv(&mut events).await {
            Event::Options(..) => {}
            Event::Capabilities(name, caps) => {
                assert!(caps.history && !caps.interrupt);
                app.update(Msg::BackendCapabilities(name, caps));
            }
            Event::Agent(event) => {
                let done = matches!(
                    &event,
                    naive_client::AgentEvent::Turn {
                        change: Change::Finished(_),
                        ..
                    }
                );
                app.update(Msg::Agent(event));
                if done {
                    break;
                }
            }
            Event::Disconnected(_, reason) => panic!("{reason}"),
        }
    }
    let turn = app.current().unwrap().latest().unwrap();
    assert_eq!(turn.status, Status::Finished(Outcome::Completed));
    assert_eq!(turn.items[0].text, "ORIGINAL");
    drop(events);
    host.shutdown().await;
    fs::write(&init, "naive.backends.register('localtest', 'example')").unwrap();
    let config = load_file(&init).unwrap();
    let (mut restored, first) = App::restore(app.saved_state());
    restored.default_backend = config.backends.default.clone();
    assert_eq!(restored.default_backend, "codex");
    assert_eq!(restored.backend(session), "localtest");
    let (mut host, mut events) = Host::new(config.backends);
    let Effect::Agent(action) = restored.dispatch(first) else {
        panic!()
    };
    host.send(restored.backend(action.session()), action)
        .unwrap();
    assert!(matches!(recv(&mut events).await, Event::Capabilities(..)));
    let Event::Agent(history) = recv(&mut events).await else {
        panic!()
    };
    restored.update(Msg::Agent(history));
    assert_eq!(
        restored.current().unwrap().turns[0].items[0].text,
        "restored"
    );
    drop(events);
    host.shutdown().await;
}

fn window_key(map: &Keymap, keys: &str) -> Command {
    let mut pending = PendingKeys::default();
    let rest = if let Some(rest) = keys.strip_prefix("<prefix>") {
        pending.start_global(map);
        rest
    } else {
        keys
    };
    let expanded = rest.replace("<leader>", &map.leader().to_string());
    let binding = naive_client::parse_keys(&expanded)
        .unwrap()
        .into_iter()
        .find_map(|token| {
            if let Some(ch) = Keymap::control_chord(&token) {
                pending.push_control(map, ch)
            } else {
                pending.push(map, token.chars().next().unwrap())
            }
        });
    let Some(Binding::Callback(id)) = binding else {
        panic!("unbound {keys}")
    };
    Command::Callback(id)
}

/// The mounted document with this key.
fn document_pane<'a>(
    panes: &'a [naive_ui::Pane],
    app: &App,
    key: &str,
) -> Option<(naive_client::PanelId, &'a naive_ui::DocumentView)> {
    panes.iter().find_map(|pane| {
        let panel = app.panels.get(pane.id)?;
        let view = pane.document()?;
        (panel.local_key() == Some(key)).then_some((pane.id, view))
    })
}

/// The row that starts an item.
fn row_of<'a>(view: &'a naive_ui::DocumentView, item: &str) -> Option<&'a naive_ui::DocumentRow> {
    view.rows.iter().find(|row| &*row.geometry.item == item)
}

/// The item under the cursor.
fn cursor_item(view: &naive_ui::DocumentView) -> Option<&str> {
    let selected = view.selected.as_ref()?;
    let row = view.rows.iter().find(|row| row.key == *selected)?;
    Some(&row.geometry.item)
}

/// Move the cursor of a focused document with `j` and `k`.
fn move_to(runtime: &mut Runtime, app: &mut App, key: &str, item: &str) {
    for _ in 0..50 {
        let panes = runtime.compose(app, 100, 24);
        let (_, view) = document_pane(panes, app, key).expect("a document");
        let at = cursor_item(view)
            .and_then(|at| view.rows.iter().position(|row| &*row.geometry.item == at));
        let to = view.rows.iter().position(|row| &*row.geometry.item == item);
        let step = match (at.expect("a cursor"), to.expect("a visible item")) {
            (at, to) if at == to => return,
            (at, to) if at < to => 'j',
            _ => 'k',
        };
        let step = PendingKeys::default().push_for(app, step, |_| None);
        run(runtime, app, step.expect("a document motion"));
    }
    panic!("the cursor never reached {item}");
}

mod checkouts;
mod delegation;
mod lua;
mod moves;
mod net;
mod options;
mod picker;
mod process;
mod requests;
mod roles;
mod runtimepath;
mod sessions;
mod workspace;

#[test]
fn key_preview_delay_accepts_zero_and_rejects_negative_values() {
    let config = parse("naive.g.which_key_delay = 0").unwrap();
    assert!(config.appearance.key_preview_delay.is_zero());
    assert!(parse("naive.g.which_key_delay = -1").is_err());
}

#[test]
fn terminal_snapshots_and_close_requests_follow_the_live_resource() {
    let mut rt = parse("").unwrap().runtime;
    let mut app = App::default();
    app.open("/work".into());
    rt.compose(&mut app, 120, 24);
    app.show_new_terminal(
        42,
        naive_client::TerminalSpec {
            host: None,
            cwd: "/work".into(),
            argv: vec!["test".into()],
        },
        naive_client::TerminalPlacement::Window,
    )
    .unwrap();
    rt.compose(&mut app, 120, 24);
    let resource = app.terminals()[0].resource;
    let eval = |rt: &mut Runtime, app: &mut App, code: &str| {
        rt.run_action(app, "naive.eval", "run", code)
            .unwrap()
            .0
            .single()
    };
    eval(
        &mut rt,
        &mut app,
        "saved_term = naive.terminals.list()[1].resource; assert(naive.terminals.text(saved_term) == nil)",
    );
    app.set_terminal_text(resource, || Some("one\n  two\n界  \n\n".into()));
    let effect = eval(
        &mut rt,
        &mut app,
        r#"
        local t = naive.terminals
        assert(t.text(saved_term) == "one\n  two\n界")
        assert(t.text(saved_term, {lines = 2}) == "  two\n界")
        assert(t.text(saved_term, {lines = 0}) == "")
        assert(t.text(saved_term, {lines = 400}) == t.text(saved_term))
        assert(t.close(saved_term) and not t.close(saved_term))
    "#,
    );
    assert_eq!(effect, Effect::CloseTerminal(42));
    assert_eq!(app.terminal_windows().count(), 1);
    app.terminal_exited(resource);
    rt.compose(&mut app, 120, 24);
    assert_eq!(app.terminal_windows().count(), 0);
    assert_eq!(
        eval(
            &mut rt,
            &mut app,
            "assert(#naive.terminals.list() == 0 and not naive.terminals.close(saved_term) and naive.terminals.text(saved_term) == nil)"
        ),
        Effect::None
    );
}

#[test]
fn canonical_keys_are_shared_with_dialogs_and_terminal_chords() {
    let map = parse(
        r#"
 naive.keymap.set("n","<A-x>","<Cmd>quit<CR>")
 naive.keymap.set("n","<S-Tab>",naive.panels.normal)
 naive.keymap.set("n","<Enter>","<Cmd>quit<CR>")
 naive.keymap.set("n","<Space>q","<Cmd>quit<CR>")
 naive.keymap.set("t","<F3><Enter>",naive.panels.normal)
 naive.keymap.del("t","<F12>")
 "#,
    )
    .unwrap()
    .keymap;
    let mut pending = PendingKeys::default();
    for keys in ["<A-x>", "<S-Tab>", "<CR>", " q", "<f12>"] {
        let mut action = None;
        for token in naive_client::parse_keys(keys).unwrap() {
            action = pending.push_key(&map, naive_client::Key::canonical(token));
        }
        assert!(matches!(action, Some(Binding::Callback(_))), "{keys:?}");
    }
    use naive_client::modal::{Mode as TextMode, Step, TextView};
    for keys in ["\r", " q"] {
        let mut stream = map.modal.clone().unwrap().stream();
        let mut step = Step::Pass;
        for ch in keys.chars() {
            step = stream
                .key(
                    TextView::Draft {
                        text: "draft",
                        revision: 0,
                        cursor: 0,
                        anchor: None,
                    },
                    TextMode::Normal,
                    ch,
                )
                .unwrap();
        }
        assert!(
            matches!(step, Step::Action(cmd) if cmd.callback.is_some()),
            "{keys:?}"
        );
    }
    assert_eq!(map.terminal_match(&["<F12>".into()]), (false, None));
    assert_eq!(map.terminal_match(&["<F3>".into()]), (true, None));
    assert!(matches!(
        map.terminal_match(&["<F3>".into(), "<CR>".into()]),
        (false, Some(Binding::Callback(_)))
    ));
}
