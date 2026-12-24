//! Run each step in a separate process, as the agent does.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn dev(dir: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_naive"))
        .arg("dev")
        .args(args)
        .current_dir(dir)
        .env("NAIVE_DATA_DIR", dir.join("data"))
        .env("XDG_CONFIG_HOME", dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!dir.join("data/naive.db").exists());
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn input_resize_click_and_replay_share_the_rendered_frame() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| dev(dir.path(), args);
    fs::create_dir(dir.path().join("naive")).unwrap();
    fs::write(
        dir.path().join("naive/init.lua"),
        "error('personal config')",
    )
    .unwrap();
    let initial = run(&["start", "--size", "80x16"]);
    assert!(
        ["alpha", "beta", "gamma"]
            .iter()
            .all(|name| initial.contains(name))
    );
    let wide = run(&["type", "be"]);
    assert!(wide.contains("/work/beta"));
    let narrow = run(&["resize", "46x14"]);
    assert!(narrow.contains("beta") && !narrow.contains("/work/beta"));
    assert!(!narrow.contains("alpha") && !narrow.contains("gamma"));
    let row = narrow.lines().position(|s| s.contains("beta")).unwrap();
    let saved = run(&["save"]);
    assert!(run(&["click", "6", &row.to_string()]).contains("/work/beta"));
    let inspect: Value = serde_json::from_str(&run(&["inspect"])).unwrap();
    assert_eq!(inspect["size"], json!([46, 14]));
    assert_eq!(inspect["mode"], "Insert");
    assert!(
        inspect["windows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["id"] == inspect["focused"])
    );
    assert!(run(&["keys", "<Esc><leader>s"]).contains("Sessions"));
    assert_eq!(run(&["fixture", &saved]), narrow);
    assert_eq!(run(&["reload"]), narrow);
}

#[test]
fn simulations_never_start_providers_or_plugin_processes() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| dev(dir.path(), args);
    fs::write(
        dir.path().join("config.lua"),
        r#"
        naive.keymap.set("n", "X", function()
          naive.system({"touch", "leaked"}, {cwd="."}, function(r) naive.notify(r.error) end)
        end)
    "#,
    )
    .unwrap();
    let scenario = include_str!("../../../examples/preview.json");
    let screen = run(&["fixture", scenario]);
    assert!(screen.contains("1 awaiting input") && screen.contains("sidebar"));
    let output = run(&["--config", "config.lua", "keys", "X"]);
    assert!(output.contains("Processes are disabled"), "{output}");
    assert!(!dir.path().join("leaked").exists());
    run(&["fixture", scenario]);
    let requests = run(&["keys", "<prefix>sbeta<CR><leader>r"]);
    assert!(requests.contains("Approve") && requests.contains("Decline"));
    run(&["keys", "<CR>"]);
    let result = run(&["reply", "Testing 界A & <ok>"]);
    assert!(result.contains("界A & <ok>"));
    let svg = run(&["screen", "--svg"]);
    assert!(svg.contains("<svg") && svg.contains("&amp;") && svg.contains("&lt;"));
}

#[test]
fn invalid_input_cannot_replace_a_working_scenario() {
    let dir = tempfile::tempdir().unwrap();
    let original = dev(dir.path(), &["start"]);
    for args in [
        ["resize", "65535x65535"],
        ["reply", "no turn"],
        ["keys", "<unknown>"],
        ["fixture", r#"{"backend":"demo"}"#],
        ["fixture", r#"{"sessions":{}}"#],
        ["fixture", r#"{"steps":[{"lua":{"code":"return 1"}}]}"#],
        ["lua", "error('failed probe')"],
        ["fixture", r#"{"steps":[{"run":{"file":"bad.lua"}}]}"#],
        ["fixture", r#"{"steps":[{"type":{"text":false}}]}"#],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_naive"))
            .arg("dev")
            .args(args)
            .current_dir(dir.path())
            .env("NAIVE_DATA_DIR", dir.path().join("data"))
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(dev(dir.path(), &["screen"]), original);
    }
}

#[test]
fn lua_runs_once_in_the_ui_and_replay_cannot_execute_code() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| dev(dir.path(), args);
    let scenario = include_str!("../../../examples/preview.json");
    let original = run(&["fixture", scenario]);
    let saved = run(&["save"]);
    let result = run(&[
        "lua",
        "--",
        "print(naive.projects.current()); naive.windows.split('right'); return 42",
    ]);
    assert!(result.starts_with("/work/gamma\n42\n"), "{result}");
    assert_eq!(result.matches("Transcript · live").count(), 2);
    assert_eq!(run(&["save"]), saved);
    assert_eq!(run(&["screen"]), original);

    fs::write(
        dir.path().join("probe.lua"),
        "error('unexpected execution')",
    )
    .unwrap();
    for keys in [
        ":lua error('unexpected')<CR>",
        ":luafile probe.lua<CR>",
        ":luascratch<CR>",
    ] {
        run(&["fixture", scenario]);
        run(&["keys", keys]);
        let state: Value = serde_json::from_str(&run(&["inspect"])).unwrap();
        assert_eq!(state["notice"], "Use preview lua to run trusted code");
    }
}

#[test]
fn scripts_drive_independent_clients_without_saving() {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in ["runtime/tests/headless.lua", "examples/headless.lua"] {
        dev(dir.path(), &["run", root.join(file).to_str().unwrap()]);
    }
    assert!(!dir.path().join("data/previews").exists());
}

#[test]
fn plugins_can_replace_the_provider_and_extend_replay_without_rebuilding() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("plugin.lua"),
        r#"
        local preview = require("naive.preview")
        preview.backend = "demo"
        preview.register("review", {"text"}, "Review", function(app, args)
          app:submit(args.text)
        end)
    "#,
    )
    .unwrap();
    fs::create_dir(dir.path().join("lua")).unwrap();
    let provider = |label| {
        let code = r#"
            return { connect = function()
              return { submit = function(run, text)
                run:started("demo")
                run:final("reply", "LABEL " .. text)
                run:finish("completed")
              end }
            end }
        "#;
        fs::write(
            dir.path().join("lua/demo.lua"),
            code.replace("LABEL", label),
        )
        .unwrap();
    };
    provider("first");
    let run = |args: &[&str]| {
        dev(
            dir.path(),
            &[&["--plugin", "plugin.lua"][..], args].concat(),
        )
    };
    run(&["fixture", r#"{"sessions":[{"path":"/work/demo"}]}"#]);
    assert!(run(&["actions"]).contains("review text"));
    assert!(run(&["review", "change"]).contains("first change"));
    provider("second");
    assert!(run(&["reload"]).contains("second change"));
}

#[test]
fn assistant_image_links_render_inside_and_outside_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::create_dir(dir.path().join("screens")).unwrap();
    for path in ["screens/one shot.png", "screens/two.PNG", "outside.png"] {
        fs::copy(root.join("docs/transcript.png"), dir.path().join(path)).unwrap();
    }
    dev(
        dir.path(),
        &[
            "run",
            root.join("runtime/tests/images.lua").to_str().unwrap(),
        ],
    );
}

#[test]
fn visual_draft_mappings_receive_the_selected_graphemes_and_shape() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("config.lua"),
        r#"
        naive.keymap.set("x", "gx", function(text, kind)
          naive.notify(kind .. " " .. text:gsub("\n", "|"))
        end, { scope = "draft" })
    "#,
    )
    .unwrap();
    fs::write(
        dir.path().join("visual.lua"),
        r#"
        local app = naive.headless.new({width = 80, height = 24})
        app:open("/work")
        app:feed("ia12z<C-n>b34z<C-n>c56z<Esc>ggl<C-v>ljj")
        local function expect(text) assert(app:screen():find(text, 1, true), app:screen()) end
        expect("V-BLOCK")
        app:feed("gx")
        expect("block 12|34|56")
        app:feed("ggl<C-v>ljjcXY<Esc>")
        expect("bXYz")
        app:feed("uggV")
        expect("V-LINE")
        app:feed("gx")
        expect("line a12z")
        app:feed("ggviwgx")
        expect("character a12z")
        app:feed("ggR")
        expect("REPLACE")
        app:feed("fo<Esc>j0.")
        expect("fo4z")
    "#,
    )
    .unwrap();
    dev(dir.path(), &["--config", "config.lua", "run", "visual.lua"]);
}

#[test]
fn modal_plugins_share_operators_and_registers_across_surfaces() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("config.lua"),
        r#"
        local modal = require("naive.modal")
        modal.operator("m", function(value, name)
          naive.g.snapshot = value
          naive.g.register = name
        end)
        modal.text.objects.ix = function(text) return text:find("green", 1, true) end
        modal.text.motions.z = modal.text.motions.w
        naive.keymap.set("n", "<leader>H", function()
          local rows = {"one", "two", "three"}
          local cursor, anchor = 1, nil
          local function read(a, b)
            return { kind = "hunk", text = table.concat(rows, " ", a, b) }
          end
          local hunks = modal.new {
            position = function() return cursor, anchor, #rows end,
            select = function(i, from) cursor, anchor = i, from end,
            read = read, objects = { ih = read },
          }
          naive.ui.float {
            mode = "normal", keys = { n = hunks:keys(naive.ui.close) },
            render = function()
              return {width = 20, height = 3, view = naive.ui.text(rows)}
            end,
          }
        end)
    "#,
    )
    .unwrap();
    fs::write(
        dir.path().join("modal.lua"),
        r#"
        local app = naive.headless.new({width=100, height=24})
        app:open("/work/source")
        app:submit("question")
        app:notify("reply", {session=1, text="answer"})
        app:feed('<Esc><Esc>"amia')
        app:lua([[assert(naive.g.snapshot.text == "answer" and naive.g.register == "a")]])
        app:feed("ired green<Esc>0miw")
        app:lua([[assert(naive.g.snapshot.text == "red" and naive.g.register == nil)]])
        app:feed("zviwm")
        app:lua([[assert(naive.g.snapshot.text == "green")]])
        app:feed("0dix")
        app:lua([[assert(naive.sessions.draft(1) == "red ")]])
        app:feed('u0"byiw')
        app:lua([[assert(require("naive.modal").get("b").text == "red")]])
        app:feed('<C-k>"bp')
        app:lua([[assert(naive.sessions.draft(1) == "red green\n\nred")]])
        app:feed('<leader>Hjmih')
        app:lua([[assert(naive.g.snapshot.kind == "hunk" and naive.g.snapshot.text == "two")]])
        app:feed('vj"cy<Esc>')
        app:lua([[assert(require("naive.modal").get("c").text == "two three")]])
        app:feed('"ayia')
        app:open("/work/target")
        app:feed('ikeep<Esc>"ap')
        app:lua([[assert(naive.sessions.draft(2) == "keep\n\nanswer")]])
    "#,
    )
    .unwrap();
    dev(dir.path(), &["--config", "config.lua", "run", "modal.lua"]);
}

#[test]
fn shared_visual_and_operator_mappings_resolve_ranges_on_the_focused_surface() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("config.lua"),
        r#"
        naive.keymap.set({"x", "o"}, "iz", function(ctx)
          if ctx.text then
            assert(ctx.scope == "draft")
            return ctx.text:find("%a+", ctx.cursor)
          end
          assert(ctx.scope == "conversation")
          return 1, ctx.size
        end)
        naive.keymap.set("o", "ih", function(ctx)
          assert(ctx.mode == "o" and ctx.operator == "y" and ctx.register == "b")
          return ctx.cursor, ctx.cursor + ctx.count - 1
        end, {scope = "draft"})
        naive.keymap.set({"o", "v"}, "ie", function() return 1, 1 end, {scope = "draft"})
        naive.keymap.set("n", "<leader>Z", function()
          naive.keymap.del({"o", "x"}, "iz")
        end)
    "#,
    )
    .unwrap();
    fs::write(
        dir.path().join("ranges.lua"),
        r#"
        local app = naive.headless.new({width=100, height=24})
        app:open("/work/source")
        for i=1,2 do
          app:submit("q"..i)
          app:notify("reply", {session=1, text="a"..i})
        end
        app:feed('<Esc><Esc>"ayiz')
        app:lua([[local r = require("naive.modal").get("a"); assert(r.first == 1 and r.last == 2)]])
        app:feed("viz")
        assert(app:screen():find("VISUAL", 1, true))
        app:feed('yired green blue<Esc>0"b2y2ih')
        app:lua([[assert(require("naive.modal").get("b").text == "red ")]])
        app:feed('wvizy')
        app:lua([[assert(require("naive.modal").get().text == "green")]])
        app:feed('0dizw.')
        app:lua([[assert(naive.sessions.draft(1) == "  blue")]])
        app:feed('uu0ciznew<Esc>')
        app:lua([[assert(naive.sessions.draft(1) == "new green blue")]])
        app:feed('0di<Esc>vi<Esc>')
        assert(app:screen():find("VISUAL", 1, true))
        app:feed('<Esc><leader>Zdiz')
        app:lua([[assert(naive.sessions.draft(1) == "new green blue")]])
        app:feed('cc🍊x<Esc>0die')
        assert(app:screen():find("splits a grapheme", 1, true))
        app:lua([[assert(naive.sessions.draft(1) == "🍊x")]])
    "#,
    )
    .unwrap();
    dev(dir.path(), &["--config", "config.lua", "run", "ranges.lua"]);
}
