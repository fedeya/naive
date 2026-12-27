//! The same init.lua configures a daemon, its clients, or both in one process.
use super::*;

const ROLES: [Role; 3] = [Role::Combined, Role::Daemon, Role::Client];

/// What a user writes, with registrations for both sides at the top level.
const INIT: &str = r#"
    naive.g.mapleader = ","
    naive.o.conceallevel = 0
    naive.backends.setup("codex", { reasoning = "high" })
    naive.backends.register("echo", "backends.echo")
    naive.g.backend = "echo"
    naive.pack.add("naive.epic", { item_chars = 120 })
    naive.pack.add("naive.worktrees")
    naive.keymap.set("n", "<leader>x", naive.windows.zoom)
    naive.keymap.set("n", "<leader>f", "projects.pick")
    require("naive.modal").text.normal.Z = "line"
    naive.modal.operator("m", function() end)
    naive.commands.add("hello", function() naive.notify("Hello") end, { desc = "Greet" })
    naive.tools.register("hello", { description = "Greet", run = function() return "Hello" end })
    naive.instructions.add("style", "Write short answers.")
    naive.schedules.register("hello", { run = function() end })
    naive.checkouts.create = naive.checkouts.git()
    naive.colorscheme("paper")
    naive.ui.root(function() return naive.ui.text("Root") end)
    close_float = naive.ui.float({ focusable = false, render = function() end })
    naive.defaults.setup({ header = false })
    naive.transcript.gutter = 3
    sides = {}
    naive.on_daemon(function() sides[#sides + 1] = "daemon" end)
    naive.on_client(function() sides[#sides + 1] = "client" end)
"#;

fn load(source: &str, role: Role) -> Config {
    parse_config(source, None, role).unwrap_or_else(|e| panic!("{}: {e}", role.name()))
}

struct Side {
    runtime: Runtime,
    app: App,
}

impl Side {
    fn new(source: &str, role: Role) -> Self {
        let config = load(source, role);
        let mut app = App::default();
        app.keymap = config.keymap;
        let mut side = Self {
            runtime: config.runtime,
            app,
        };
        side.lua(
            r#"
            function eq(expected, actual)
              local a, b = naive.json.encode({ expected }), naive.json.encode({ actual })
              if a ~= b then error("expected " .. a .. ", got " .. b, 2) end
            end
            function fails(text, fn, ...)
              local ok, reason = pcall(fn, ...)
              if ok or not tostring(reason):find(text, 1, true) then
                error(("expected an error with %q, got %s"):format(text, reason), 2)
              end
            end
            "#,
        );
        side
    }

    /// Run code as an action. What waits goes in `naive.defer`.
    fn lua(&mut self, code: &str) {
        self.runtime
            .lua
            .globals()
            .set("code", format!("{code}\nreturn ''"))
            .unwrap();
        self.runtime
            .lua
            .load("package.loaded.role_step = { run = assert(load(code, 'step')) }")
            .exec()
            .unwrap();
        self.runtime
            .run_action(&mut self.app, "role_step", "run", "")
            .unwrap();
        self.check();
    }

    fn check(&self) {
        if let Some(error) = self.app.notice().filter(|s| s.starts_with("Lua · ")) {
            panic!("{}: {error}", self.runtime.role().name());
        }
    }
}

/// A daemon and a client in separate Lua states. JSON is all that crosses.
struct Pair {
    daemon: Side,
    client: Side,
}

impl Pair {
    fn new(source: &str) -> Self {
        let mut pair = Self {
            daemon: Side::new(source, Role::Daemon),
            client: Side::new(source, Role::Client),
        };
        pair.connect();
        pair
    }

    fn connect(&mut self) {
        for side in [&mut self.daemon, &mut self.client] {
            side.lua(
                r#"
                sent = {}
                receive = naive.bridge._attach(function(message, peer)
                  sent[#sent + 1] = naive.json.encode({ message = message, peer = peer })
                end)
                "#,
            );
        }
        self.settle();
    }

    /// Deliver messages until both sides are quiet.
    fn settle(&mut self) {
        for _ in 0..50 {
            let mut busy = self.deliver(true);
            busy |= self.deliver(false);
            for side in [&mut self.daemon, &mut self.client] {
                while side
                    .runtime
                    .next_timer()
                    .is_some_and(|due| due <= std::time::Instant::now())
                {
                    side.runtime.update(&mut side.app, Msg::Timer);
                    side.check();
                    busy = true;
                }
            }
            if !busy {
                return;
            }
        }
        panic!("the bridge never settles");
    }

    fn deliver(&mut self, up: bool) -> bool {
        let (from, to) = if up {
            (&self.client, &self.daemon)
        } else {
            (&self.daemon, &self.client)
        };
        let messages: Vec<String> = from
            .runtime
            .lua
            .load("local list = sent sent = {} return list")
            .eval()
            .unwrap();
        for message in &messages {
            to.runtime
                .lua
                .load(
                    "local message, up = ... message = naive.json.decode(message)
                     receive(message.message, up and 'client-1' or message.peer)",
                )
                .call::<()>((message.as_str(), up))
                .unwrap();
        }
        !messages.is_empty()
    }
}

#[test]
fn one_init_file_loads_in_every_role() {
    for role in ROLES {
        let mut side = Side::new(INIT, role);
        side.lua(&format!("eq({:?}, naive.role)", role.name()));
        side.lua(match role {
            Role::Combined => r#"eq({ "daemon", "client" }, sides)"#,
            Role::Daemon => r#"eq({ "daemon" }, sides)"#,
            Role::Client => r#"eq({ "client" }, sides)"#,
        });
        side.lua("close_float()");
        side.lua("assert(require('naive.epic').is_enabled() and require('naive.worktrees').is_enabled())");
        let hint = side.app.keymap.hint(Binding::Pick);
        assert_eq!(hint == Some(",f"), role.has_client(), "{hint:?}");
    }
}

#[test]
fn a_file_loads_for_the_role_that_the_caller_names() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("init.lua");
    fs::write(&file, INIT).unwrap();
    let source = Source::Explicit(file);
    assert_eq!(source.load().unwrap().runtime.role(), Role::Combined);
    for role in ROLES {
        let config = source.load_as(role).unwrap();
        assert_eq!(config.runtime.role(), role);
        assert_eq!(config.backends.default, "echo");
    }
    let missing = r#"naive.g.backend = "nobody""#;
    assert!(parse_config(missing, None, Role::Daemon).is_err());
    let client = load(missing, Role::Client);
    assert_eq!(client.backends.default, "nobody");
}

#[test]
fn a_call_for_the_other_side_names_the_role_and_the_wrapper() {
    for (role, code, name, wrapper) in [
        (
            Role::Daemon,
            "naive.windows.open({})",
            "naive.windows",
            "on_client",
        ),
        (
            Role::Daemon,
            "naive.windows.zoom()",
            "naive.windows",
            "on_client",
        ),
        (
            Role::Daemon,
            "naive.buffers.current()",
            "naive.buffers",
            "on_client",
        ),
        (Role::Daemon, "naive.tabs.next()", "naive.tabs", "on_client"),
        (
            Role::Daemon,
            "naive.panels.focus('left')",
            "naive.panels",
            "on_client",
        ),
        (
            Role::Daemon,
            "naive.ui.select({}, {})",
            "naive.ui.select",
            "on_client",
        ),
        (
            Role::Daemon,
            "naive.ui.prompt({})",
            "naive.ui.prompt",
            "on_client",
        ),
        (
            Role::Daemon,
            "naive.ui.picker({})",
            "naive.ui.picker",
            "on_client",
        ),
        (
            Role::Daemon,
            "naive.ui.input('Name')",
            "naive.ui.input",
            "on_client",
        ),
        (
            Role::Client,
            "naive.tools.call()",
            "naive.tools.call",
            "on_daemon",
        ),
    ] {
        let error = parse_config(code, None, role)
            .err()
            .expect(code)
            .to_string();
        for part in [name, wrapper, &format!("current role: {}", role.name())] {
            assert!(error.contains(part), "{code}: {error}");
        }
        assert!(error.contains("init.lua:1"), "{code}: {error}");
        load(&format!("naive.{wrapper}(function() {code} end)"), role);
    }
}

#[test]
fn registrations_for_the_other_side_do_nothing() {
    let mut daemon = Side::new(INIT, Role::Daemon);
    daemon.lua(
        r#"
        local found = {}
        for _, tool in ipairs(naive.tools.list("/work")) do found[tool.name] = true end
        assert(found.hello and found.start_epic and found.delegate_task)
        eq(0, #naive.commands.complete("hello"))
        "#,
    );
    let mut client = Side::new(INIT, Role::Client);
    client.lua(
        r#"
        eq(0, #naive.tools.list("/work"))
        eq(0, #naive.instructions.list())
        eq("hello", naive.commands.complete("hello")[1].label)
        -- Pickers still offer the agents that init.lua adds.
        local names = {}
        for _, name in ipairs(naive.backends.list()) do names[name] = true end
        assert(names.echo and names.codex)
        "#,
    );
}

#[test]
fn each_role_loads_its_half_of_the_bundled_plugins() {
    let halves = |role| {
        let runtime = load(INIT, role).runtime;
        let has = |name: &str| {
            let loaded: Table = runtime.lua.load("return package.loaded").eval().unwrap();
            loaded.contains_key(name).unwrap()
        };
        let mut found = vec![];
        for module in ["naive.epic", "naive.worktrees", "naive.github"] {
            for (side, expected) in [
                ("daemon", role != Role::Client),
                ("client", role != Role::Daemon),
            ] {
                let name = format!("{module}.{side}");
                assert_eq!(has(&name), expected, "{name} in {role:?}");
                found.push(name);
            }
        }
        for name in [
            "naive.defaults.layout",
            "naive.defaults.keymaps",
            "naive.pickers",
            "naive.transcript",
            "naive.notifications",
            "naive.components.sidebar",
            "naive.recap.client",
            "naive.moves.client",
            "naive.reports.client",
        ] {
            let expected = role != Role::Daemon || name == "naive.transcript";
            assert_eq!(has(name), expected, "{name} in {role:?}");
        }
        for name in ["naive.defaults.tools", "naive.titles"] {
            assert_eq!(has(name), role != Role::Client, "{name} in {role:?}");
        }
    };
    for role in ROLES {
        halves(role);
    }
}

#[test]
#[cfg(not(feature = "live-lua"))]
fn every_bundled_module_loads_in_every_role() {
    for role in ROLES {
        let mut side = Side::new("", role);
        side.lua(
            r#"
            local names, failed = {}, {}
            for name in pairs(package.preload) do names[#names + 1] = name end
            table.sort(names)
            for _, name in ipairs(names) do
              local ok, reason = pcall(require, name)
              if not ok then failed[#failed + 1] = name .. " · " .. tostring(reason) end
            end
            if #failed > 0 then error(table.concat(failed, "\n"), 0) end
            "#,
        );
    }
}

#[test]
fn events_and_calls_cross_the_bridge_as_plain_data() {
    let mut pair = Pair::new("");
    pair.daemon.lua(
        r#"
        naive.bridge.on("demo.ping", function(payload) pinged = payload end)
        naive.bridge.handle("demo.add", function(args)
          naive.sleep(1)
          return { sum = args.a + args.b, empty = naive.json.decode("[]") }
        end)
        naive.bridge.handle("demo.refuse", function() return nil, "Not today" end)
        naive.bridge.handle("demo.fail", function() error("Broken", 0) end)
        "#,
    );
    pair.client.lua(
        r#"
        naive.bridge.on("demo.news", function(payload) news = payload end)
        naive.bridge.emit("demo.ping", { list = { 1, 2 }, text = "é" })
        results = {}
        naive.bridge.call("demo.add", { a = 1, b = 2 }, function(result) results.add = result end)
        for _, name in ipairs({ "refuse", "fail", "missing" }) do
          naive.bridge.call("demo." .. name, nil, function(result, reason) results[name] = { result, reason } end)
        end
        naive.defer(0, function() waited = naive.bridge.call("demo.add", { a = 3, b = 4 }) end)
        fails("plain data", naive.bridge.emit, "demo.ping", { fn = function() end })
        "#,
    );
    pair.daemon
        .lua(r#"naive.bridge.emit("demo.news", "Hello")"#);
    pair.wait("return waited ~= nil and results.add ~= nil");
    pair.daemon
        .lua(r#"eq({ list = { 1, 2 }, text = "é" }, pinged)"#);
    pair.client.lua(
        r#"
        eq("Hello", news)
        eq({ sum = 3, empty = naive.json.decode("[]") }, results.add)
        eq(7, waited.sum)
        eq("Not today", results.refuse[2])
        eq("Broken", results.fail[2])
        eq("Nothing answers demo.missing", results.missing[2])
        "#,
    );
}

#[test]
fn a_lost_connection_fails_calls_and_a_new_one_reloads_shared_state() {
    let mut pair = Pair::new(r#"state = naive.bridge.shared("demo.state")"#);
    pair.daemon
        .lua(r#"state.set("old", 1) state.set("kept", 1)"#);
    pair.settle();
    pair.client.lua(
        r#"
        eq(1, state.get("old"))
        fails("only the daemon writes", state.set, "old", 2)
        naive.bridge.call("demo.never", nil, function(_, reason) lost = reason end)
        sent = {}
        naive.bridge._attach(nil)
        "#,
    );
    pair.daemon
        .lua(r#"state.set("old", nil) state.set("kept", 2) sent = {}"#);
    pair.settle();
    pair.client.lua(r#"eq("The connection was lost", lost)"#);
    pair.connect();
    pair.client
        .lua(r#"eq(nil, state.get("old")) eq(2, state.get("kept"))"#);

    let mut alone = Side::new("", Role::Daemon);
    alone.lua(
        r#"
        naive.bridge.emit("demo.news", "Nobody listens")
        naive.bridge.call("demo.anything", nil, function(_, reason) eq("No client is connected", reason) end)
        "#,
    );
}

#[test]
fn a_call_that_failed_with_its_connection_is_never_sent() {
    let mut pair = Pair::new("");
    pair.daemon.lua(
        r#"
        ran = {}
        naive.bridge.handle("demo.run", function(name) ran[#ran + 1] = name return name end)
        naive.bridge.on("demo.event", function(name) ran[#ran + 1] = name end)
        "#,
    );
    pair.client.lua(
        r#"
        reasons = {}
        function ask(name)
          naive.bridge.call("demo.run", name, function(_, reason) reasons[name] = reason or "answered" end)
        end
        naive.bridge._attach(nil)
        ask("offline")
        naive.bridge.emit("demo.event", "offline event")
        naive.bridge._attach(nil)
        "#,
    );
    pair.settle();
    pair.client
        .lua(r#"eq({ offline = "The connection was lost" }, reasons)"#);
    pair.connect();
    pair.client.lua(r#"ask("online")"#);
    pair.settle();
    pair.daemon.lua(r#"eq({ "online" }, ran)"#);
    pair.client.lua(r#"eq("answered", reasons.online)"#);
}

#[test]
fn a_client_queues_calls_only_until_its_first_connection() {
    let mut pair = Pair {
        daemon: Side::new("", Role::Daemon),
        client: Side::new("", Role::Client),
    };
    pair.daemon
        .lua(r#"naive.bridge.handle("demo.run", function(name) return name end)"#);
    let ask = r#"naive.bridge.call("demo.run", "early", function(...) early = { ... } end)"#;
    pair.client.lua(ask);
    pair.connect();
    pair.client.lua(r#"eq({ "early" }, early)"#);

    pair.client = Side::new("", Role::Client);
    pair.client.lua(ask);
    pair.client.lua("naive.bridge._attach(nil)");
    pair.connect();
    pair.client
        .lua(r#"eq(nil, early[1]) eq("The connection was lost", early[2])"#);
}

#[test]
fn an_earlier_connection_cannot_deliver_or_answer_anything() {
    let mut pair = Pair::new("");
    pair.daemon.lua(
        r#"
        heard = {}
        naive.bridge.on("demo.event", function(name) heard[#heard + 1] = name end)
        naive.bridge.handle("demo.slow", function()
          naive.task.wait(function(done) finish = done end)
          return "late"
        end)
        -- One message is on its way and one arrives after the connection ends.
        old = receive
        old({ type = "request", id = 90, method = "demo.slow" }, "client-1")
        "#,
    );
    pair.settle();
    pair.client.lua(
        r#"
        old = receive
        naive.bridge.call("demo.slow", nil, function(_, reason) lost = reason end)
        sent = {}
        old({ type = "reply", id = 1, payload = "in flight" })
        "#,
    );
    pair.daemon.lua(
        r#"assert(finish) old({ type = "event", topic = "demo.event", payload = "in flight" })"#,
    );
    pair.connect();
    pair.daemon.lua(
        r#"
        old({ type = "event", topic = "demo.event", payload = "after" })
        finish()
        eq({}, sent)
        receive({ type = "event", topic = "demo.event", payload = "new" }, "client-1")
        "#,
    );
    pair.settle();
    pair.daemon.lua(r#"eq({ "new" }, heard)"#);
    pair.client.lua(r#"eq("The connection was lost", lost)"#);
}

#[test]
fn clearing_a_group_of_the_other_role_keeps_the_listeners_of_this_one() {
    let source = r#"
        heard = {}
        for _, role in ipairs({ "daemon", "client" }) do
          naive.group("demo", { role = role }):on("demo", function() heard[#heard + 1] = role end)
        end
        cleared = naive.group("demo", { role = other, clear = true })
        cleared:clear()
        naive.dispatch("demo")
    "#;
    for (role, other, expected) in [
        (Role::Daemon, "client", r#"{ "daemon" }"#),
        (Role::Client, "daemon", r#"{ "client" }"#),
        (Role::Combined, "client", r#"{ "daemon" }"#),
        (Role::Combined, "daemon", r#"{ "client" }"#),
        (Role::Daemon, "daemon", "{}"),
        (Role::Client, "client", "{}"),
    ] {
        let mut side = Side::new(&format!("other = {other:?}\n{source}"), role);
        side.lua(&format!("eq({expected}, heard)"));
    }
}

#[test]
fn a_client_reads_files_and_runs_programs_where_the_sessions_are() {
    let mut pair = Pair::new("");
    pair.daemon.lua(
        r#"
        naive.system = function(command, opts)
          eq({ "git", "status" }, command)
          eq("/far/project", opts.cwd)
          return { code = 0, stdout = opts.binary and "\0\255é" or "clean", stderr = "" }
        end
        naive.fs.read = function(path)
          if path == "/far/image" then return "\137PNG\0\200" end
          return nil, "Not found"
        end
        naive.fs.index = function(path)
          eq("/far/project", path)
          return function(query, limit) return { query .. limit } end
        end
        "#,
    );
    pair.client.lua(
        r#"
        naive.system = function() error("ran on the wrong computer") end
        naive.fs.read = naive.system
        naive.defer(0, function()
          local host = naive.host
          text = host.system({ "git", "status" }, { cwd = "/far/project" })
          bytes = host.system({ "git", "status" }, { cwd = "/far/project", binary = true })
          image = host.read("/far/image")
          _, missing = host.read("/far/nothing")
          found = host.index("/far/project")("main", 5)
        end)
        "#,
    );
    pair.wait("return found ~= nil");
    pair.client.lua(
        r#"
        eq("clean", text.stdout)
        assert(bytes.stdout == "\0\255é")
        assert(image == "\137PNG\0\200")
        eq("Not found", missing)
        eq({ "main5" }, found)
        "#,
    );
}

/// The same session on both sides, which number it differently.
const SESSIONS: &str = r#"
    sessions = { {
      id = naive.role == "client" and 7 or 1, uuid = "s1", title = "Login", active = naive.role ~= "daemon", saved = true, ready = true,
      busy = false, status = "done", background = 0, visited = 1, provider = "codex", options = {},
      conversation_provider = "codex", cwd = "/work", root = "/work", project = "work", links = {}, updated_at = 1,
    } }
    naive.sessions.list = function(opts)
      local found = {}
      for _, session in ipairs(sessions) do
        if (not opts or not opts.id or session.id == opts.id) and (not opts or not opts.uuid or session.uuid == opts.uuid) then
          found[#found + 1] = session
        end
      end
      return found
    end
    naive.sessions.turns = function() end
    naive.sessions.set_link = function(id, key, value)
      naive.sessions.list({ id = id })[1].links[key] = value
    end
"#;

impl Pair {
    fn with_sessions(source: &str) -> Self {
        let mut pair = Self::new(source);
        pair.both(SESSIONS);
        pair
    }

    fn both(&mut self, code: &str) {
        self.daemon.lua(code);
        self.client.lua(code);
    }

    /// Short timers need a moment. Stop once the client is done.
    fn wait(&mut self, code: &str) {
        for _ in 0..200 {
            self.settle();
            if self.client.runtime.lua.load(code).eval().unwrap() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let notice = notification(&self.client.runtime);
        panic!("never happened: {code} · notice {notice:?}");
    }
}

#[test]
fn an_epic_keeps_its_notes_in_the_daemon_and_shows_them_in_the_client() {
    let mut pair = Pair::with_sessions(r#"naive.pack.add("naive.epic")"#);
    pair.daemon.lua(
        r#"
        disk = {}
        require("naive.epic").directory = "/far/epics"
        naive.fs.read = function(path) return disk[path] end
        naive.fs.write = function(path, text) disk[path] = text return true end
        naive.fs.mkdir = function() return true end
        started = naive.tools.call(sessions[1], nil, "start_epic", {
          title = "Move login", items = { { section = "Plan", text = "Port tokens" } },
        })
        "#,
    );
    let link: String = pair
        .daemon
        .runtime
        .lua
        .load(r#"return sessions[1].links["epic:notes"]"#)
        .eval()
        .unwrap();
    pair.client.runtime.lua.globals().set("epic", link).unwrap();
    pair.client.lua(
        r#"
        naive.fs.read = function() error("read the notes on the wrong computer") end
        sessions[1].links["epic:notes"] = epic
        require("naive.editor").open = function(path) edited = path return true end
        opened, naive.windows.open = {}, function(resource) opened[1] = resource end
        naive.defer(0, function()
          for _, command in ipairs(naive.commands.complete("epics")) do command.run() end
        end)
        "#,
    );
    pair.wait("return opened[1] ~= nil");
    pair.client.lua(
        r#"
        naive.defer(0, function()
          notes = naive.bridge.call("epic.notes", epic)
          _, missing = naive.bridge.call("epic.notes", "20200101-nothing")
        end)
        "#,
    );
    pair.wait("return missing ~= nil");
    pair.client.lua(
        r#"
        assert(notes.text:find("Move login", 1, true) and notes.text:find("- Port tokens", 1, true))
        eq("/far/epics/" .. epic .. ".md", notes.path)
        assert(missing:find("Notes not found", 1, true))
        "#,
    );
}

#[test]
fn epic_notes_that_arrive_late_show_their_sections() {
    let mut pair = Pair::with_sessions(
        r#"
        naive.on_client(function()
          local register = naive.resources.register
          function naive.resources.register(scheme, provider)
            if scheme == "epic" then epic_view = provider end
            return register(scheme, provider)
          end
        end)
        naive.pack.add("naive.epic")
        "#,
    );
    pair.daemon.lua(
        r##"
        require("naive.epic").directory = "/far/epics"
        naive.fs.read = function() return "# Move login\n\n## Plan\n\n- Port tokens\n" end
        "##,
    );
    pair.client.lua(
        r#"
        sessions[1].links["epic:notes"] = "a"
        view = epic_view.open("epic://a")
        function shown()
          local found = {}
          local function walk(value)
            if type(value) == "string" then found[#found + 1] = value end
            if type(value) == "table" then for _, item in pairs(value) do walk(item) end end
          end
          walk(view.render({ id = 1, width = 80, height = 30 }))
          return table.concat(found, "\n")
        end
        assert(not shown():find("Port tokens", 1, true))
        "#,
    );
    pair.settle();
    pair.client.lua(
        r#"
        local text = shown()
        for _, part in ipairs({ "Move login", "Plan", "Port tokens" }) do
          assert(text:find(part, 1, true), text)
        end
        local function edit()
          local function find(node)
            if type(node) ~= "table" then return end
            if type(node.keys) == "table" and node.keys.e then return node.keys.e end
            for _, item in pairs(node) do
              local key = find(item)
              if key then return key end
            end
          end
          find(view.render({ id = 1, width = 80, height = 30 }))()
        end
        local opened, notices = {}, {}
        require("naive.editor").open = function(path) opened[#opened + 1] = path return true end
        naive.notify = function(text) notices[#notices + 1] = text end
        naive.host.remote = true
        edit()
        eq({ "These notes are on another computer · /far/epics/a.md" }, notices)
        eq(0, #opened)
        naive.host.remote = false
        edit()
        eq({ "/far/epics/a.md" }, opened)
        "#,
    );
}

#[test]
fn a_hidden_epic_cancels_its_poll() {
    let mut pair = Pair::with_sessions(
        r#"
        naive.on_client(function()
          local register = naive.resources.register
          function naive.resources.register(scheme, provider)
            if scheme == "epic" then epic_view = provider end
            return register(scheme, provider)
          end
        end)
        naive.pack.add("naive.epic")
        "#,
    );
    pair.daemon
        .lua(r##"naive.fs.read = function() return "# Move login\n" end"##);
    pair.client.lua(
        r#"
        sessions[1].links["epic:notes"] = "a"
        armed, on = {}, {}
        local defer, cancel = naive.defer, naive.cancel_timer
        function naive.defer(ms, callback, ...)
          if ms == require("naive.epic").poll_ms then armed[callback] = true end
          return defer(ms, callback, ...)
        end
        function naive.cancel_timer(callback)
          armed[callback] = nil
          return cancel(callback)
        end
        epic_view.open("epic://a").setup({ on = function(_, name, callback) on[name] = callback end })
        on.visible()
        "#,
    );
    pair.settle();
    pair.client.lua(
        r#"
        assert(next(armed), "a visible epic polls")
        on.hidden()
        assert(not next(armed), "a hidden epic keeps its timer")
        on.visible()
        on.dispose()
        "#,
    );
    pair.settle();
    pair.client
        .lua(r#"assert(not next(armed), "a late reply armed a closed epic")"#);
}

#[test]
fn worktrees_are_measured_and_cleaned_by_the_daemon() {
    let init = r#"
        naive.pack.add("naive.worktrees", { cleanup = { ["/work"] = { command = { "/tools/clean" } } } })
    "#;
    let mut pair = Pair::with_sessions(init);
    pair.daemon.lua(
        r#"
        sessions[2] = { id = 2, uuid = "s2", cwd = "/trees/old", root = "/work", ready = true, status = "done",
          background = 0, updated_at = 1000000, links = {} }
        naive.terminals.list = function() return {} end
        cleaned = {}
        naive.system = function(argv, opts)
          local out = ""
          if argv[2] == "worktree" then
            out = "worktree /work\0branch refs/heads/main\0\0worktree /trees/old\0branch refs/heads/old\0\0"
          elseif argv[2] == "rev-parse" then
            out = "/trees/old\n/work/.git\n"
          elseif argv[1] == "du" then
            out = "2048\t/trees/old\n"
          else
            eq({ "/tools/clean" }, argv)
            cleaned[#cleaned + 1] = opts.cwd
          end
          return { code = 0, stdout = out, stderr = "" }
        end
        "#,
    );
    pair.client.lua(
        r#"
        naive.system = function() error("looked at the wrong computer") end
        notices, seen = {}, {}
        naive.notify = function(text) notices[#notices + 1] = text end
        naive.ui.select = function(items, opts)
          seen[#seen + 1] = opts.header .. " · " .. select(2, opts.format_item(items[1]) , "")
          return items[#items]
        end
        naive.defer(0, function() naive.commands.complete("worktrees")[1].run() end)
        "#,
    );
    pair.wait(r#"return notices[#notices] == "Cleanup completed""#);
    pair.daemon.lua(r#"eq({ "/trees/old" }, cleaned)"#);
    pair.client
        .lua(r#"eq(2, #seen) assert(seen[2]:find("2.0 MiB", 1, true), seen[2])"#);
}

#[test]
fn the_daemon_writes_recaps_and_suggestions_for_its_clients() {
    let mut pair = Pair::with_sessions("");
    pair.both(
        r#"
        naive.agent.providers.codex = naive.agent.providers.codex or function() end
        naive.sessions.turns = function() return { { index = 3, prompt = "Port", items = { { kind = "message", text = "Hi" } } } } end
        naive.sessions.revision = function() return 1 end
        "#,
    );
    pair.daemon.lua(
        r#"
        naive.agent.ask = function() return "  Ported\nthe tokens " end
        naive.emit("session.signal", {
          session = sessions[1], data = { kind = "prompt_suggestion", text = "Add a test" },
        })
        "#,
    );
    pair.client.lua(
        r#"
        naive.agent.ask = function() error("asked from the client") end
        sessions[1].conversation = require("naive.events").local_events()
        sessions[1].conversation.on = function() return function() end end
        naive.resources.visible = function() return true end
        recap = require("naive.recap")
        recap.command()
function shown()
          local node = recap.render({ session = sessions[1], owns_draft = true, height = 30, width = 80 })
          local line = node and node.text[#node.text]
          return line and line[2].text
        end
        "#,
    );
    pair.wait(r#"return shown() == "Ported the tokens""#);
    pair.client.lua(
        r#"
        local text, keys = require("naive.suggestions").for_draft(sessions[1])
        eq("Add a test", text)
        keys["<Esc>"]()
        eq(nil, require("naive.suggestions").for_draft(sessions[1]))
        "#,
    );
}

#[test]
fn the_daemon_checks_pull_requests_and_shares_their_conflicts() {
    let mut pair = Pair::with_sessions("");
    let url = "https://github.com/acme/app/pull/7";
    pair.both(&format!(r#"url = {url:?} sessions[1].links[url] = "open""#));
    pair.daemon.lua(
        r#"
        naive.system = function(argv, opts, done)
          asked = table.concat(argv, " ")
          local result = { error = "offline", code = 1, stdout = "", stderr = "" }
          if done then return done(result) end
          return result
        end
        require("naive.github").conflicts.set(url, true)
        "#,
    );
    pair.settle();
    pair.client.lua(
        r##"
        naive.system = function() error("asked from the client") end
        eq("#7 conflicts", require("naive.github").label(sessions[1]))
        naive.windows.session = function() return 7 end
        naive.notify = function(text) notice = text end
        require("naive.github").refresh()
        "##,
    );
    pair.wait("return notice ~= nil");
    pair.daemon.lua("assert(asked)");
}

#[test]
fn a_client_answers_the_approval_of_a_checkout() {
    let mut pair = Pair::with_sessions("");
    pair.both(r#"sessions[1].status, sessions[1].ready = "preparing", false"#);
    pair.daemon.lua(
        r#"
        fails("Name one of naive.checkouts.views", naive.checkouts.approval, sessions[1], "Trust?", {}, function() end)
        naive.defer(0, function()
          choice = naive.checkouts.approval(sessions[1], "Trust?", {
            { id = "cancel", label = "Cancel" }, { id = "remember", label = "Remember" },
          }, { view = "demo", data = { command = "make" } })
        end)
        "#,
    );
    pair.settle();
    pair.client.lua(
        r#"
        item = naive.checkouts.pending(sessions[1])
        eq("Trust?", item.title)
        eq("needs_input", require("naive.conversation").status(sessions[1]))
        naive.checkouts.views.demo = function(shown, answer)
          eq("make", shown.data.command)
          answer(2)
        end
        naive.defer(0, function() item.open() end)
        "#,
    );
    pair.settle();
    pair.daemon.lua(r#"eq("remember", choice)"#);
    pair.client
        .lua("eq(nil, naive.checkouts.pending(sessions[1])) item.open(1)");
}

#[test]
fn only_the_daemon_prepares_the_directory_of_a_session() {
    for role in [Role::Combined, Role::Client] {
        for hook in ["", "naive.checkouts.on_create = record"] {
            let mut side = Side::new(
                &format!(
                    r#"
                    ran = {{}}
                    function record() ran[#ran + 1] = "hook" end
                    naive.checkouts.create = function(path, done) ran[#ran + 1] = path end
                    {hook}
                    naive.checkouts.on_submit = naive.checkouts.on_submit or record
                    "#
                ),
                role,
            );
            let new = naive_client::NewSession {
                prompt: Some("fix it".into()),
                prepare: true,
                ..Default::default()
            };
            let (token, _) = side.app.launch("/work".into(), new).unwrap();
            side.runtime
                .update(&mut side.app, Msg::Resolved(token, Ok("/work".into())));
            side.check();
            let session = side.app.current().unwrap();
            assert!(session.queued(), "{role:?}");
            let started = matches!(session.setup, Some(naive_client::Setup::Running { .. }));
            assert_eq!(started, role.has_daemon(), "{role:?}");
            side.lua(match (role, hook) {
                (Role::Client, _) => "eq({}, ran)",
                (_, "") => r#"eq({ "/work" }, ran)"#,
                _ => r#"eq({ "hook", "/work" }, ran)"#,
            });
            if role == Role::Client {
                side.lua(
                    r#"
                    fails("wrap in naive.on_daemon", naive.sessions.prepare, 1)
                    fails("wrap in naive.on_daemon", naive.sessions.place, 1, { cwd = "/work" })
                    eq({}, ran)
                    "#,
                );
            }
        }
    }
}

#[test]
fn a_client_describes_schedules_without_keeping_what_they_run() {
    let source = r#"
        kept = setmetatable({}, { __mode = "k" })
        do
          local run, ready = function() return kept end, function() return kept end
          kept[run], kept[ready] = true, true
          naive.schedules.register("note", {
            run = run, ready = ready, describe = function(entry) return "Note " .. entry.args.text end,
          })
        end
    "#;
    for role in ROLES {
        let mut side = Side::new(source, role);
        side.lua(
            r#"
            collectgarbage() collectgarbage()
            count = 0
            for _ in pairs(kept) do count = count + 1 end
            eq(naive.role == "client" and 0 or 2, count)
            eq("Note A", naive.schedules.describe({ action = "note", args = { text = "A" }, next = 1 }).what)
            "#,
        );
    }
}

#[test]
fn notices_and_finished_turns_of_the_daemon_reach_the_client() {
    let mut pair = Pair::with_sessions(r#"naive.on("session.idle", function(e) idle = e end)"#);
    pair.daemon.lua(
        r#"
        progress = naive.notify("Fetching", { kind = "loading" })
        naive.emit("session.finish", { session = sessions[1], outcome = "completed" })
        "#,
    );
    pair.wait("return idle ~= nil");
    pair.client
        .lua(r#"eq("Login", idle.session.title) assert(idle.announce)"#);
    assert!(
        notification(&pair.client.runtime)
            .unwrap()
            .contains("Agent finished")
    );
    pair.daemon.lua(r#"progress:update("Fetched")"#);
    pair.settle();
    assert_eq!(notification(&pair.client.runtime).unwrap(), "Fetched");
    pair.daemon
        .lua("assert(idle and not package.loaded['naive.notifications'])");
}

#[test]
fn enabling_a_plugin_from_a_client_also_enables_it_in_the_daemon() {
    let mut pair = Pair::new("");
    pair.client.lua(r#"naive.pack.enable("naive.epic")"#);
    pair.settle();
    pair.both(r#"assert(require("naive.epic").is_enabled())"#);
    pair.daemon.lua(r#"assert(naive.tools.has("start_epic"))"#);
    pair.client
        .lua(r#"assert(naive.tools.has("start_epic") and #naive.tools.list("/work") == 0)"#);
}

#[test]
fn a_third_party_package_loads_one_file_per_role() {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let path = dir.path().join("lua").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    for side in ["daemon", "client"] {
        let text =
            format!("return {{ setup = function(opts) log[#log + 1] = {side:?} .. opts.n end }}");
        write(&format!("split/{side}.lua"), &text);
    }
    write(
        "single.lua",
        "return { setup = function() log[#log + 1] = 'single' end }",
    );
    write(
        "functions.lua",
        "return { daemon = function() log[#log + 1] = 'd' end, client = function() log[#log + 1] = 'c' end }",
    );
    let file = dir.path().join("init.lua");
    let init = r#"
        log = {}
        naive.pack.add("split", { n = 1 })
        naive.pack.add("single")
        naive.pack.add("functions")
        assert(not pcall(naive.pack.add, "split", { n = 2 }))
        assert(not pcall(naive.pack.add, "missing"))
        log = table.concat(log, " ")
    "#;
    fs::write(&file, init).unwrap();
    for (role, expected) in [
        (Role::Combined, "client1 daemon1 single c d"),
        (Role::Daemon, "daemon1 single d"),
        (Role::Client, "client1 single c"),
    ] {
        let runtime = Source::Explicit(file.clone())
            .load_as(role)
            .unwrap()
            .runtime;
        assert_eq!(
            runtime.lua.globals().get::<String>("log").unwrap(),
            expected
        );
    }
}

#[test]
fn the_side_that_switches_agents_remembers_their_options() {
    for role in ROLES {
        let mut side = Side::new("", role);
        side.lua(
            r#"
            local event = naive.dispatch("session.before_backend_change", { session = { saved = true } })
            eq(true, event.remember)
            "#,
        );
    }
}

#[test]
fn a_client_never_opens_a_remote_file_in_the_local_editor() {
    let mut pair = Pair::new("");
    pair.daemon.lua(
        r#"
        naive.system = function(command)
          return { code = command[5] == "/far/main.rs" and 0 or 3, stdout = "fn main() {}", stderr = "" }
        end
        "#,
    );
    pair.client.lua(
        r#"
        opened, notices = 0, {}
        require("naive.editor").open = function() opened = opened + 1 return true end
        naive.notify = function(text) notices[#notices + 1] = text end
        naive.host.remote = true
        naive.defer(0, function()
          for _, path in ipairs({ "/far/main.rs", "/far/gone.rs" }) do require("naive.links").open(path) end
          naive.host.remote = false
          require("naive.links").open("/far/main.rs")
        end)
        "#,
    );
    pair.wait("return opened > 0");
    pair.client.lua(
        r#"
        eq(1, opened)
        eq({ "This file is on another computer · /far/main.rs", "File not found · /far/gone.rs" }, notices)
        "#,
    );
}

#[test]
fn a_daemon_controls_its_notices_of_any_kind() {
    let mut pair = Pair::new("");
    let shown = |pair: &Pair| notification(&pair.client.runtime);
    pair.daemon
        .lua(r#"notice = naive.notify("Paused", { duration = 0 })"#);
    pair.settle();
    assert_eq!(shown(&pair).unwrap(), "Paused");
    pair.daemon
        .lua(r#"notice:update("Still paused", { duration = 0 })"#);
    pair.settle();
    assert_eq!(shown(&pair).unwrap(), "Still paused");
    pair.daemon.lua("notice:close()");
    pair.settle();
    assert_eq!(shown(&pair), None);
    pair.daemon.lua(r#"notice:update("Again")"#);
    pair.settle();
    assert_eq!(shown(&pair), None);

    pair.daemon
        .lua(r#"notice = naive.notify("Fetching", { kind = "loading" })"#);
    pair.daemon
        .lua(r#"notice:update("Fetched", { duration = 0 })"#);
    pair.settle();
    pair.daemon.lua("notice:close()");
    pair.settle();
    assert_eq!(shown(&pair), None);
}

#[test]
fn mcp_inspects_the_daemon_session_without_sending_private_values() {
    let mut pair = Pair::with_sessions(
        r#"
        naive.mcp.add("docs", function(ctx)
          eq("daemon", naive.role)
          eq(1, ctx.session)
          eq("fast", ctx.model)
          return { url = "https://example.test", headers = { Key = "private-value" } }
        end)
        "#,
    );
    pair.daemon.lua(
        r#"
        sessions[1].options = { { id = "model", value = "fast" } }
        fails("only available in a client", naive.mcp.show)
        eq("docs", naive.mcp.list()[1])
        "#,
    );
    pair.client.lua(
        r#"
        fails("only available in the daemon", naive.mcp.resolve, {})
        naive.ui.select = function(items) rows = items end
        naive.defer(0, naive.mcp.show)
        "#,
    );
    pair.settle();
    pair.client.lua(
        r#"
        eq("docs", rows[1].name)
        assert(rows[1].detail:find("Headers · Key", 1, true))
        assert(not naive.json.encode(rows):find("private-value", 1, true))
        "#,
    );
}

#[test]
fn mcp_relays_run_beside_the_provider_and_only_report_status_to_the_client() {
    let mut pair = Pair::with_sessions(
        r#"naive.mcp.add("docs", { url = "https://example.test", headers = { Key = "upstream-key" } })"#,
    );
    pair.daemon.lua(
        r#"
        naive.net.relay = function(opts)
          eq(1, opts.session)
          eq("upstream-key", opts.headers.Key)
          answer = opts.on_result
          return { url = "http://127.0.0.1:1234/1", token = "local-key", close = function() closed = true end }
        end
        ctx = naive.tools.inspect(sessions[1])
        local server = naive.mcp.prepare(ctx).docs
        eq("Bearer local-key", server.headers.Authorization)
        answer({ method = "POST", status = 503 })
        "#,
    );
    pair.client.lua(
        r#"
        for _, key in ipairs({ "prepare", "prune", "status" }) do
          fails("only available in the daemon", naive.mcp[key])
        end
        naive.ui.select = function(items) rows = items end
        naive.defer(0, naive.mcp.show)
        "#,
    );
    pair.settle();
    pair.client.lua(
        r#"
        eq("server failed (503)", rows[1].state)
        for _, value in ipairs({ "upstream-key", "local-key", "127.0.0.1" }) do
          assert(not naive.json.encode(rows):find(value, 1, true))
        end
        "#,
    );
    pair.daemon
        .lua("naive.mcp.clear() naive.mcp.prune(ctx) eq(true, closed)");
}

#[test]
fn mcp_opens_the_browser_in_the_local_client_and_exchanges_on_the_daemon() {
    let mut pair = Pair::with_sessions(
        r#"
        naive.mcp.add("docs", function()
          return { url = "https://mcp.example.com/mcp", oauth = {
            issuer = "https://auth.example.com", client_id = "demo", client_secret = "daemon-secret",
          } }
        end)
        "#,
    );
    let stub = include_str!("../../../../../runtime/tests/oauth_stub.lua");
    pair.daemon
        .lua(&format!("stub = (function()\n{stub}\nend)()"));
    pair.daemon.lua(
        r#"
        world = stub.new()
        world.act = function(run) run() end
        local encode = naive.json.encode
        wire = ""
        naive.json.encode = function(value)
          local text = encode(value)
          if type(value) == "table" and value.message then wire = wire .. text end
          return text
        end
        "#,
    );
    pair.client.lua(
        r#"
        fails("only available in the daemon", naive.mcp.account, "docs")
        require("naive.oauth").open = function(url) opened = url end
        naive.ui.select = function(items, opts)
          function press(key)
            for _, action in ipairs(opts.actions) do
              if action.key == key then
                return action.run(items[1])
              end
            end
            error("missing " .. key)
          end
        end
        naive.notify = function(text) notice = text end
        naive.host.remote = true
        naive.defer(0, function() naive.mcp.show() press("<C-s>") end)
        "#,
    );
    pair.settle();
    pair.daemon.lua("eq(0, world.listeners)");
    pair.client.lua(
        r#"
        assert(notice:find("same computer", 1, true), notice)
        naive.host.remote = false
        naive.defer(0, function() press("<C-s>") end)
        "#,
    );
    pair.settle();
    pair.client.lua(
        r#"
        assert(opened and opened:find("https://auth.example.com/authorize?", 1, true), notice)
        naive.clipboard.write = function(text) copied = text end
        naive.defer(0, function() naive.mcp.show() press("<C-y>") end)
        "#,
    );
    pair.settle();
    pair.client.lua("eq(opened, copied)");
    let opened: String = pair.client.runtime.lua.globals().get("opened").unwrap();
    pair.daemon
        .runtime
        .lua
        .globals()
        .set("url", opened)
        .unwrap();
    pair.daemon.lua(
        r#"
        eq(nil, world.opened)
        world.opened = url
        assert(world.approve():find("200 OK", 1, true))
        assert(world.saved():find("access-1", 1, true))
        "#,
    );
    pair.settle();
    pair.client
        .lua(r#"naive.defer(0, function() naive.mcp.show() press("<C-x>") end)"#);
    pair.settle();
    pair.daemon.lua(
        r#"
        eq("", world.saved())
        for _, value in ipairs({ "access-1", "refresh-1", "daemon-secret", world.grants[1].code_verifier }) do
          assert(not wire:find(value, 1, true))
        end
        assert(wire:find("code_challenge", 1, true))
        world.cleanup()
        "#,
    );
}
