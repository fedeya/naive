//! The same init.lua configures a daemon, its clients, or both in one process.
use super::*;

mod wire;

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
    naive.keymap.set("n", "<leader>f", naive.panels.normal)
    local remove_group = naive.keymap.group("<leader>g", "Git")
    assert(type(naive.keymap.groups()) == "table")
    remove_group()
    naive.keymap.set("n", "Z", "V")
    naive.keymap.set({"n","x"}, "m", function(ctx) return ctx:operator(function() end) end)
    naive.commands.add("hello", function() naive.notify("Hello") end, { desc = "Greet" })
    naive.tools.register("hello", { description = "Greet", run = function() return "Hello" end })
    naive.instructions.add("style", "Write short answers.")
    naive.schedules.register("hello", { run = function() end })
    naive.checkouts.create = naive.checkouts.git()
    local remove = naive.display.register(function() return { group = "context" } end)
    remove()
    naive.display.remove_context()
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
            let bridge: Table = side.runtime.lent.get("bridge").unwrap();
            let attach: Function = bridge.get("attach").unwrap();
            let peer: Function = bridge.get("peer").unwrap();
            side.runtime
                .lua
                .load(
                    r#"
                local attach, peer = ...
                sent = {}
                receive = attach(function(message, target)
                  sent[#sent + 1] = naive.json.encode({ message = message, peer = target })
                end)
                if naive.role == "daemon" then peer("client-1", true) end
                "#,
                )
                .call::<()>((attach, peer))
                .unwrap();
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
        side.lua(&format!(
            "eq({}, naive.keymap.hint(naive.panels.normal))",
            if role.has_client() { "\",f\"" } else { "nil" }
        ));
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
            "naive.ui.pane_bounds()",
            "naive.ui.pane_bounds",
            "on_client",
        ),
        (
            Role::Daemon,
            "naive.ui.draft_cursor()",
            "naive.ui.draft_cursor",
            "on_client",
        ),
        (
            Role::Daemon,
            "naive.terminals.close()",
            "naive.terminals.close",
            "on_client",
        ),
        (
            Role::Daemon,
            "naive.terminals.text()",
            "naive.terminals.text",
            "on_client",
        ),
        (
            Role::Daemon,
            "naive.terminals.list()",
            "naive.terminals.list",
            "on_client",
        ),
        (
            Role::Daemon,
            "naive.locations.mark()",
            "naive.locations",
            "on_client",
        ),
        (
            Role::Daemon,
            "naive.statusline.render({})",
            "naive.statusline",
            "on_client",
        ),
        (
            Role::Daemon,
            "naive.ui.input('Name')",
            "naive.ui.input",
            "on_client",
        ),
        (
            Role::Daemon,
            "naive.registers.get()",
            "naive.registers",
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
        local weak = setmetatable({}, { __mode = "v" })
        local function register()
          local function setup() end
          weak[1] = setup
          return naive.buffers.after_setup(setup)
        end
        local stop = register()
        collectgarbage("collect")
        assert(weak[1] == nil, "the daemon retained a client keymap hook")
        stop()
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
fn empty_config_boots_the_distribution_for_each_role() {
    for role in ROLES {
        Side::new("", role).lua(
            r#"
            local client, daemon = naive.role ~= "daemon", naive.role ~= "client"
            for _, name in ipairs({ "commands", "keymaps", "layout" }) do
              eq(client, not not package.loaded["naive.defaults." .. name])
            end
            for _, name in ipairs({ "instructions", "tools", "daemon" }) do
              eq(daemon, not not package.loaded["naive.defaults." .. name])
            end
            eq(client, not not package.loaded["naive.recap.client"])
            eq(daemon, not not package.loaded["naive.recap.daemon"])
            eq(client, not not package.loaded["naive.sounds"])
            local active = {}
            for _, item in ipairs(naive.pack.list()) do active[item.module] = item.enabled end
            eq(client, active["naive.sounds"])
            eq(true, active["naive.recap"])
            for _, name in ipairs({ "new", "sounds", "recap" }) do
              eq(client, naive.commands.description(name) ~= nil)
            end
            if client then eq("Windows", naive.keymap.groups()["<C-w>"]) end
            if daemon then
              assert(naive.tools.has("link_pull_request"))
              eq("naive", naive.instructions.list()[1])
              fails("already handled", naive.bridge.handle, "recap.generate", function() end)
            end
            fails("already booted", naive.defaults.disable, "naive.sounds")
            fails("already booted", naive.defaults.clear)
            "#,
        );
    }
}

#[test]
fn explicit_setup_installs_defaults_at_the_call_site() {
    for role in ROLES {
        let mut side = Side::new(
            r#"
            naive.keymap.group("<C-w>", "Before")
            naive.keymap.del("n", "H")
            naive.defaults.disable("naive.recap")
            require("naive.defaults").setup { leader = false }
            if naive.role ~= "daemon" then
              assert(naive.keymap.groups()["<C-w>"] == "Windows")
              assert(naive.commands.description("sounds"))
            end
            naive.keymap.group("<C-w>", "After")
            assert(not pcall(naive.defaults.clear))
            assert(not pcall(naive.defaults.disable, "naive.sounds"))
            "#,
            role,
        );
        if role.has_client() {
            let mut keys = PendingKeys::default();
            assert!(matches!(
                keys.push(&side.app.keymap, 'H'),
                Some(Binding::Callback(_))
            ));
            assert_eq!(side.app.keymap.continuations(" ", false).count(), 0);
        }
        side.lua(
            r#"
            naive.defaults.setup()
            assert(not package.loaded["naive.recap.client"] and not package.loaded["naive.recap.daemon"])
            if naive.role ~= "daemon" then eq("After", naive.keymap.groups()["<C-w>"]) end
            "#,
        );
    }
}

#[test]
fn disabled_plugins_stay_unloaded_until_explicit_pack_activation() {
    for role in ROLES {
        for setup in [
            "",
            "naive.defaults.setup(); naive.defaults.setup { leader = false }",
        ] {
            let mut side = Side::new(
                &format!(
                    r#"
                    assert(not pcall(naive.defaults.disable, false))
                    assert(not pcall(naive.defaults.disable, "naive.sound"))
                    naive.defaults.disable("naive.sounds")
                    naive.defaults.disable("naive.recap")
                    {setup}
                    "#
                ),
                role,
            );
            side.lua(
                r#"
                local function absent()
                  assert(not naive.commands.description("sounds"))
                  assert(not naive.commands.description("recap"))
                  for _, item in ipairs(naive.pack.list()) do
                    if item.name == "sounds" or item.name == "recap" then assert(not item.enabled) end
                  end
                  if naive.role ~= "daemon" then
                    local parts = require("naive.components.conversation")
                    fails("Unknown part", parts.render, parts, {}, "recap")
                  end
                  naive.bridge.handle("recap.generate", function() end)()
                end
                naive.defaults.setup { sidebar = false }
                naive.defaults.setup()
                fails("already booted", naive.defaults.disable, "naive.recap")
                fails("already booted", naive.defaults.clear)
                absent()
                for _, module in ipairs({ "naive.recap", "naive.recap.client", "naive.recap.daemon", "naive.sounds" }) do
                  assert(not package.loaded[module], module)
                end
                local events = naive.sessions.events
                local function counts()
                  return { #events.finished.listeners, #events.request.listeners, #events.idle.listeners,
                    #naive.terminals.bell.listeners }
                end
                local before = counts()
                require("naive.sounds")
                require("naive.recap")
                require("naive.recap.client")
                require("naive.recap.daemon")
                absent()
                eq(before, counts())
                naive.pack.add("naive.recap")
                naive.pack.add("naive.sounds")
                if naive.role ~= "client" then
                  fails("already handled", naive.bridge.handle, "recap.generate", function() end)
                end
                if naive.role ~= "daemon" then
                  assert(naive.commands.description("sounds") and naive.commands.description("recap"))
                  require("naive.components.conversation"):render({ owns_draft = false }, "recap")
                  for i, n in ipairs(counts()) do eq(before[i] + 1, n) end
                  naive.scope("sounds", { clear = true }):close()
                  naive.scope("recap", { clear = true }):close()
                  eq(before, counts())
                  assert(not naive.commands.description("sounds") and not naive.commands.description("recap"))
                  naive.defaults.setup()
                  eq(before, counts())
                end
                "#,
            );
        }
    }
}

#[test]
fn cleared_distribution_leaves_core_registrations_usable() {
    for role in ROLES {
        let mut side = Side::new(
            r#"
            naive.defaults.clear()
            naive.commands.add("mine", function() called = true end, "My command")
            naive.keymap.set("n", "Z", "<Cmd>mine<CR>")
            naive.tools.register("mine", { description = "My tool", run = function() end })
            naive.instructions.add("mine", "My instructions")
            naive.ui.root(function() return naive.ui.text("Mine") end)
            "#,
            role,
        );
        let mut keys = PendingKeys::default();
        assert_eq!(keys.push(&side.app.keymap, ':'), None);
        if role.has_client() {
            assert!(matches!(
                keys.push(&side.app.keymap, 'Z'),
                Some(Binding::Callback(_))
            ));
        }
        side.lua(
            r#"
            naive.defaults.setup()
            for _, module in ipairs({ "defaults.commands", "defaults.keymaps", "defaults.layout", "defaults.arguments",
                "defaults.tools", "defaults.instructions", "defaults.daemon", "sounds", "recap", "recap.client",
                "recap.daemon", "notifications", "titles" }) do
              assert(not package.loaded["naive." .. module], module)
            end
            assert(not naive.commands.description("new") and not next(naive.keymap.groups()))
            if naive.role ~= "daemon" then
              assert(naive.transcript and naive.markdown and naive.ui.root())
              naive.commands.exec("mine")
              assert(called)
            end
            if naive.role ~= "client" then
              eq({ "mine" }, naive.instructions.list())
              local tools = naive.tools.list("/work")
              eq(1, #tools)
              eq("mine", tools[1].name)
            end
            "#,
        );
    }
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
        "#,
    );
    pair.client
        .runtime
        .lent
        .get::<Table>("bridge")
        .unwrap()
        .get::<Function>("attach")
        .unwrap()
        .call::<()>(mlua::Value::Nil)
        .unwrap();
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
        "#,
    );
    let detach = |side: &Side| {
        side.runtime
            .lent
            .get::<Table>("bridge")
            .unwrap()
            .get::<Function>("attach")
            .unwrap()
            .call::<()>(mlua::Value::Nil)
            .unwrap();
    };
    detach(&pair.client);
    pair.client.lua(
        r#"
        ask("offline")
        naive.bridge.emit("demo.event", "offline event")
        "#,
    );
    detach(&pair.client);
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
    pair.client
        .runtime
        .lent
        .get::<Table>("bridge")
        .unwrap()
        .get::<Function>("attach")
        .unwrap()
        .call::<()>(mlua::Value::Nil)
        .unwrap();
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
        r#"assert(finish) old({ type = "event", topic = "demo.event", payload = "in flight" }, "client-1")"#,
    );
    pair.connect();
    pair.daemon.lua(
        r#"
        old({ type = "event", topic = "demo.event", payload = "after" }, "client-1")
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
        local demo = naive.hook.new()
        for _, role in ipairs({ "daemon", "client" }) do
          naive.scope("demo", { role = role }):on(demo, function() heard[#heard + 1] = role end)
        end
        cleared = naive.scope("demo", { role = other, clear = true })
        cleared:clear()
        demo:run({})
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

const WORKTREES: &str = r#"
        naive.pack.add("naive.worktrees", { cleanup = { ["/work"] = { command = { "/tools/clean" } } } })
    "#;

const CHECKOUT: &str = r#"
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
    let mut pair = Pair::with_sessions(r#"naive.pack.add("naive.epic")"#);
    pair.daemon.lua(
        r##"
        require("naive.epic").directory = "/far/epics"
        naive.fs.read = function() return "# Move login\n\n## Plan\n\n- Port tokens\n" end
        "##,
    );
    pair.client.lua(
        r#"
        sessions[1].links["epic:notes"] = "a"
        local resource = naive.resources.get_or_create { uri = "epic://a", scope = "client" }
        naive.ui.root(function() return naive.ui.windows { key = "notes", resource = resource } end)
        "#,
    );
    let shown = |client: &mut Side| {
        let panes = client.runtime.compose(&mut client.app, 80, 30);
        let mut text = String::new();
        for pane in panes {
            let heading = pane.text().into_iter().flat_map(|t| &t.lines);
            for line in heading.chain(
                pane.document()
                    .into_iter()
                    .flat_map(|d| d.rows.iter().map(|r| &r.line)),
            ) {
                for span in &line.spans {
                    text.push_str(&span.text);
                }
                text.push('\n');
            }
        }
        text
    };
    assert!(!shown(&mut pair.client).contains("Port tokens"));
    pair.settle();
    let text = shown(&mut pair.client);
    for part in ["Move login", "Plan", "Port tokens"] {
        assert!(text.contains(part), "{text}");
    }
    let edit = |client: &mut Side| {
        let cmd = PendingKeys::default()
            .push_for(&client.app, 'e', |_| panic!("expected a buffer mapping"))
            .unwrap();
        run(&mut client.runtime, &mut client.app, cmd);
        client.check();
    };
    pair.client.lua(
        r#"
        opened, notices = {}, {}
        require("naive.editor").open = function(path) opened[#opened + 1] = path return true end
        naive.notify = function(text) notices[#notices + 1] = text end
        naive.host.remote = true
        "#,
    );
    edit(&mut pair.client);
    pair.client.lua(
        r#"
        eq({ "These notes are on another computer · /far/epics/a.md" }, notices)
        eq(0, #opened)
        naive.host.remote = false
        "#,
    );
    edit(&mut pair.client);
    pair.client.lua(
        r#"
        eq({ "/far/epics/a.md" }, opened)
        "#,
    );
}

#[test]
fn a_hidden_epic_cancels_its_poll() {
    let mut pair = Pair::with_sessions(r#"naive.pack.add("naive.epic")"#);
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
        local listen = naive.resources.on
        function naive.resources.on(resource, name, callback, ...)
          on[name] = callback
          return listen(resource, name, callback, ...)
        end
        resource = naive.resources.get_or_create { uri = "epic://a", scope = "client" }
        naive.resources.on = listen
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
    let mut pair = Pair::with_sessions(WORKTREES);
    pair.daemon.lua(CHECKOUT);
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
        naive.sessions.events.signal:emit({
          session = sessions[1], data = { kind = "prompt_suggestion", text = "Add a test" },
        })
        "#,
    );
    pair.client.lua(
        r#"
        naive.agent.ask = function() error("asked from the client") end
        sessions[1].conversation = naive.resources.create { render = function() return naive.ui.text("Chat") end }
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
            side.app.record_workspace_commands(role == Role::Client);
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
                side.app.take_workspace_commands();
                side.lua(
                    r#"
                    fails("wrap in naive.on_daemon", naive.sessions.prepare, 1)
                    fails("wrap in naive.on_daemon", naive.sessions.place, 1, { cwd = "/elsewhere" })
                    eq({}, ran)
                    "#,
                );
                let session = side.app.current().unwrap();
                assert_eq!(session.directory, std::path::Path::new("/work"));
                assert!(session.queued());
                assert!(side.app.take_workspace_commands().is_empty());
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
    let mut pair =
        Pair::with_sessions(r#"naive.sessions.events.idle:on(function(e) idle = e end)"#);
    pair.daemon.lua(
        r#"
        progress = naive.notify("Fetching", { kind = "loading" })
        naive.sessions.events.finished:emit({ session = sessions[1], outcome = "completed", turn_uuid = "t1" })
        "#,
    );
    pair.wait("return idle ~= nil");
    pair.client
        .lua(r#"eq("Login", idle.session.title) assert(idle.announce) eq("t1", idle.turn_uuid)"#);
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
            local event = naive.sessions.before_backend_change:run({ session = { saved = true } })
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
fn client_lua_actions_record_workspace_edits_in_order() {
    use naive_client::WorkspaceCommand;
    let mut side = Side::new("", Role::Client);
    side.app.open("/work".into());
    let session = side.app.current().unwrap().uuid;
    side.app.record_workspace_commands(true);
    side.lua(r#"naive.sessions.set_title(1, "  review  ")"#);
    side.lua(r#"naive.sessions.set_stage(1, "ready")"#);
    side.lua(r#"naive.sessions.set_link(1, "pr", "open")"#);
    assert_eq!(
        side.app.take_workspace_commands(),
        [
            WorkspaceCommand::SetTitle {
                session,
                title: Some("review".into())
            },
            WorkspaceCommand::SetStage {
                session,
                stage: Some("ready".into())
            },
            WorkspaceCommand::SetLink {
                session,
                key: "pr".into(),
                value: Some("open".into())
            },
        ]
    );
}

#[test]
fn plugins_can_replace_session_pickers_and_checkout_setup() {
    let mut side = Side::new(
        r#"
        ran = {}
        naive.sessions.set_pickers({
            projects = function() ran[#ran+1] = "projects" end,
            new_session = function() ran[#ran+1] = "new" end,
        })
        naive.sessions.set_checkout({
            created = function(id, terminal) ran[#ran+1] = {id, terminal} end,
            on_submit = naive.sessions.prepare,
            prepare = function(id, path)
                ran[#ran+1] = path
                naive.sessions.place(id, {cwd = path .. "/sandbox"})
            end,
        })
    "#,
        Role::Combined,
    );
    run(&mut side.runtime, &mut side.app, Command::Pick);
    run(&mut side.runtime, &mut side.app, Command::Insert);
    let new = naive_client::NewSession {
        prompt: Some("go".into()),
        prepare: true,
        ..Default::default()
    };
    let (token, _) = side.app.launch("/work".into(), new).unwrap();
    let update = side
        .runtime
        .update(&mut side.app, Msg::Resolved(token, Ok("/work".into())));
    side.check();
    side.lua(r#"eq({"projects","new",{1,false},"/work"},ran)"#);
    assert!(
        update
            .effects
            .iter()
            .any(|e| matches!(e,Effect::Open(_,path) if path == Path::new("/work/sandbox")))
    );
}

#[test]
fn daemon_checkout_cleanup_restores_the_previous_provider() {
    let mut side = Side::new(
        r#"
        local function provider(name)
            return {
                on_submit = naive.sessions.prepare,
                prepare = function(id, path)
                    naive.sessions.place(id, { cwd = path .. "/" .. name })
                end,
            }
        end
        naive.sessions.set_checkout(provider("base"))
        scope = naive.scope()
        local remove = naive.sessions.set_checkout(provider("temporary"))
        assert(type(remove) == "function")
        scope:defer(remove)
        "#,
        Role::Daemon,
    );
    for expected in ["/work/temporary", "/work/base"] {
        let new = naive_client::NewSession {
            prompt: Some("go".into()),
            prepare: true,
            ..Default::default()
        };
        let (token, _) = side.app.launch("/work".into(), new).unwrap();
        let update = side
            .runtime
            .update(&mut side.app, Msg::Resolved(token, Ok("/work".into())));
        side.check();
        assert!(
            update.effects.iter().any(
                |effect| matches!(effect, Effect::Open(_, path) if path == Path::new(expected))
            )
        );
        side.lua("scope:close()");
    }
}

#[test]
fn closing_picker_scopes_out_of_order_skips_removed_providers() {
    let mut side = Side::new(
        r#"
        local function register(label)
            local function pick() picked = label end
            return naive.sessions.set_pickers({projects = pick, new_session = pick})
        end
        register("base")
        remove_older = register("older")
        remove_newer = register("newer")
        remove_older()
        "#,
        Role::Client,
    );
    run(&mut side.runtime, &mut side.app, Command::Pick);
    side.lua(r#"eq("newer", picked) remove_newer() remove_older()"#);
    run(&mut side.runtime, &mut side.app, Command::Insert);
    side.lua(r#"eq("base", picked)"#);
}
