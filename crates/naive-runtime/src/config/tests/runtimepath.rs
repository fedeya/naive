use super::*;
use std::path::Path;

fn write(dir: &Path, path: &str, text: &str) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn load(dir: &Path, init: &str) -> std::io::Result<Config> {
    write(dir, "config/init.lua", init);
    load_file(&dir.join("config/init.lua"))
}

fn error(dir: &Path, init: &str) -> String {
    load(dir, init)
        .err()
        .expect("expected an error")
        .to_string()
}

#[test]
fn directories_are_searched_in_order_before_bundled_modules() {
    // Separators of package.path must stay literal in a directory name.
    let tmp = tempfile::Builder::new().prefix("a;b?").tempdir().unwrap();
    let dir = tmp.path();
    write(dir, "config/lua/first.lua", "return 'config'");
    write(dir, "one/lua/first.lua", "return 'one'");
    write(dir, "one/lua/second.lua", "return 'one'");
    write(dir, "two/lua/second.lua", "return 'two'");
    write(dir, "two/lua/plugin/init.lua", "return { ... }");
    // Loaded by the defaults before init.lua, and on first use.
    let stub = "return setmetatable({ mine = true }, { __index = function() return print end })";
    write(dir, "config/lua/naive/links.lua", stub);
    write(dir, "one/lua/naive/synth.lua", "return { mine = true }");
    load(
        dir,
        &format!(
            r#"
            local dir = {dir:?}
            local path = naive.runtimepath
            path.add(dir .. "/one")
            path.add(dir .. "/two/")
            path.add(dir .. "/one/")
            local dirs = path.list()
            assert(#dirs == 3 and dirs[1] == dir .. "/config" and dirs[2] == dir .. "/one")
            assert(require("first") == "config")
            assert(require("second") == "one")
            local args = require("plugin")
            assert(args[1] == "plugin" and args[2] == dir .. "/two/lua/plugin/init.lua")
            assert(require("naive.links").mine)
            assert(require("naive.synth").mine)
            local ok, message = pcall(require, "absent.module")
            assert(not ok and message:find(dir .. "/one/lua/absent/module.lua", 1, true), message)
            assert(not pcall(require, "/etc/hosts"))
        "#
        ),
    )
    .unwrap();
}

#[test]
fn find_returns_matching_paths_from_every_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for path in [
        "config/doc/z.md",
        "one/doc/b.md",
        "one/doc/a.md",
        "one/doc/.hidden.md",
        "one/doc/notes.txt",
        "one/themes/dark/theme.json",
        "one/themes/light/other.json",
    ] {
        write(dir, path, "");
    }
    load(
        dir,
        &format!(
            r#"
            local dir = {dir:?}
            naive.runtimepath.add(dir .. "/one")
            local function find(pattern)
              local paths = naive.runtimepath.find(pattern)
              for i, path in ipairs(paths) do
                assert(path:sub(1, #dir + 1) == dir .. "/")
                paths[i] = path:sub(#dir + 2)
              end
              return table.concat(paths, " ")
            end
            local function eq(expected, actual) assert(expected == actual, actual) end
            eq("config/doc/z.md one/doc/a.md one/doc/b.md", find("doc/*.md"))
            eq("one/doc/b.md", find("doc/b.md"))
            eq("one/themes/dark/theme.json", find("themes/*/theme.json"))
            eq("one/doc/notes.txt", find("d*c/n*t*s.*"))
            eq("", find("doc/a*a.md"))
            eq("", find("absent/*"))
            for _, pattern in ipairs({{ "", "/etc/*", "../*", "doc//a.md" }}) do
              assert(not pcall(find, pattern), pattern)
            end
        "#
        ),
    )
    .unwrap();
}

#[test]
fn mistakes_name_the_path_or_the_file_to_fix() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let relative = error(dir, "naive.runtimepath.add('my-plugin')");
    assert!(relative.contains("absolute path") && relative.contains("init.lua:1"));
    let missing = error(dir, "naive.runtimepath.add('/absent/plugin')");
    assert!(missing.contains("/absent/plugin") && missing.contains("init.lua:1"));

    write(dir, "config/lua/naive/links.lua", "return {");
    let broken = error(dir, "");
    assert!(broken.contains("lua/naive/links.lua"), "{broken}");
    assert!(Source::Bundled.load().is_ok());
}

#[tokio::test]
async fn a_backend_worker_finds_modules_in_added_directories() {
    use naive_backend::{Event, Host};
    use tokio::time::{Duration, timeout};

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    write(
        dir,
        "plugin/lua/agent/init.lua",
        r#"
        local reply = require("agent.reply")
        return { connect = function()
          return { submit = function(run)
            run:started("saved")
            run:final("reply", reply)
            run:finish("completed")
          end }
        end }
    "#,
    );
    write(
        dir,
        "plugin/lua/agent/reply.lua",
        "return 'from the plugin'",
    );
    let config = load(
        dir,
        &format!(
            "naive.runtimepath.add({:?}); naive.backends.register('mine', 'agent'); naive.g.backend = 'mine'",
            dir.join("plugin")
        ),
    )
    .unwrap();
    let mut app = App::default();
    app.default_backend = config.backends.default.clone();
    let (mut host, mut events) = Host::new(config.backends);
    app.open("/project".into());
    let session = app.current().unwrap().id;
    app.dispatch(Command::SetDraft {
        session,
        text: "hello".into(),
    });
    let Effect::Agent(action) = app.dispatch(Command::Submit) else {
        panic!()
    };
    host.send(app.backend(session), action).unwrap();
    timeout(Duration::from_secs(5), async {
        while app.current().unwrap().active_turn().is_some() {
            match events.recv().await.unwrap() {
                Event::Agent(event) => drop(app.update(Msg::Agent(event))),
                Event::Disconnected(_, reason) => panic!("{reason}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    let turn = app.current().unwrap().latest().unwrap();
    assert_eq!(turn.items[0].text, "from the plugin");
}
