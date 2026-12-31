local t = require("test")

local host = { DNSName = "work.example.ts.net.", OS = "linux", Online = true }

---Run the plugin against fake programs and dialogs.
local function fixture(files)
  naive.workspace.started:set(false)
  local dir = "/data"
  naive.fs.lock = function()
    return setmetatable({}, { __close = function() end })
  end
  local api = { ran = {}, notices = {}, prompts = {}, files = files or {}, answers = {} }
  local deferred = {}
  api.timers = {}
  naive.cancel_timer = function(fn)
    api.timers[fn] = nil
  end
  naive.executable, naive.socket = "/bin/naive", "/tmp/naive.sock"
  naive.defer = function(ms, fn)
    if ms == 0 then
      deferred[#deferred + 1] = fn
    else
      api.timers[fn] = ms
    end
  end
  naive.sleep = function()
    for _, fn in ipairs(deferred) do
      fn()
    end
    deferred = {}
  end
  naive.notify = function(text)
    api.notices[#api.notices + 1] = text
    return {
      close = function()
        api.closed = text
      end,
    }
  end
  naive.task.wait = function(start)
    local result
    start(function(value)
      result = value
    end)
    naive.sleep()
    return result
  end
  package.loaded["naive.paths"] = {
    data = function()
      return dir
    end,
  }
  io.open = function(path, mode)
    if mode == "rb" and not api.files[path] then
      return nil
    end
    return setmetatable({
      read = function()
        return api.files[path]
      end,
      write = function(self, text)
        api.files[path] = text
        return self
      end,
      close = function()
        return true
      end,
    }, { __close = function() end })
  end
  os.rename = function(from, to)
    api.files[to], api.files[from] = api.files[from], nil
    return true
  end
  naive.ui.input = function(prompt)
    api.prompts[#api.prompts + 1] = prompt
    return api.code
  end
  naive.ui.select = function(items, opts)
    api.select = opts
    api.items = items
    return api.pick and api.pick(items)
  end
  naive.ui.float = function(spec)
    api.dialog = spec
  end
  naive.system = function(command, opts, on_exit)
    local line = table.concat(command, " ")
    api.ran[#api.ran + 1] = line
    if on_exit then
      api.exit = on_exit
      local process = {
        kill = function()
          api.killed = true
        end,
      }
      local function say(event)
        opts.on_stdout { naive.json.encode(event) }
      end
      function process:write(text)
        local message = naive.json.decode(text)
        api.asked = message
        if message.type == "code" then
          say { type = "code", code = "AAAA-BBBB" }
        else
          say { type = "devices", devices = { { key = "k1", name = "laptop", paired = 0, connected = true } } }
        end
      end
      api.say = say
      if api.bind_error and line:find("--bind", 1, true) then
        naive.defer(0, function()
          opts.on_stderr { "naive: Listen 100.64.1.1:4281 · unavailable" }
          on_exit { code = 1 }
        end)
      else
        say { type = "ready" }
      end
      return process
    end
    api.options = opts
    if line == "tailscale serve status --json" then
      local rule = api.forward and { TCPForward = api.forward }
      return { code = 0, stdout = naive.json.encode { TCP = { ["4281"] = rule } }, stderr = "" }
    end
    if line == "tailscale serve --tcp=4281 off" then
      assert(api.forward == "127.0.0.1:4281")
      api.forward = nil
    end
    if api.auto and line:find("--auto", 1, true) then
      return api.auto
    end
    for pattern, answer in pairs(api.answers) do
      if line:find(pattern, 1, true) then
        if answer.lines then
          opts.on_stderr(answer.lines)
        end
        return answer
      end
    end
    return { code = 0, stdout = "", stderr = "" }
  end
  package.loaded["naive.remote"], package.loaded["naive.remote.tailscale"] = nil, nil
  api.answers["tailscale status"] = {
    code = 0,
    stderr = "",
    stdout = naive.json.encode {
      BackendState = "Running",
      Self = { DNSName = "home.example.ts.net." },
      Peer = {
        a = host,
        b = { DNSName = "phone.example.ts.net.", OS = "iOS", Online = true },
        c = { DNSName = "attic.example.ts.net.", OS = "macOS", Online = false },
      },
    },
  }
  api.answers["remote pair"] = { code = 0, stderr = "", stdout = '{"key":"aa11","name":"work"}' }
  package.loaded["naive.bridge"] = nil
  naive.bridge = require("naive.bridge")(t.host)
  package.loaded["naive.bridge"] = naive.bridge
  naive.config_args = {}
  api.remote = require("naive.remote")
  function api.tick(ms)
    local timer, delay = next(api.timers)
    t.eq(ms, delay)
    api.timers[timer] = nil
    timer()
  end
  function api.saved()
    return naive.json.decode(api.files[dir .. "/remote.json"])
  end
  return api
end

t.it("pairs once and then opens the computer by name", function()
  local app = fixture()
  app.remote.setup { auto_pair = false }
  app.code = "aaaa bbbb"
  app.remote.connect(" work.example.ts.net ")
  local target = naive.json.decode(app.remote.resolve(naive.json.encode { host = app.remote.computers()[1].address }))
  t.eq({ "/bin/naive remote pair", "/bin/naive connect -- work" }, app.ran)
  t.eq("work.example.ts.net:4281", target.tcp)
  t.eq({ "tailscale", "nc", "work.example.ts.net", "4281" }, target.command)
  t.eq({ "work", "aa11", true }, { target.name, target.key, app.options.foreground })
  t.eq(nil, target.code)
  app.remote.connect("work")
  t.eq({ 3, 1 }, { #app.ran, #app.prompts })
  t.eq("connect work", app.remote.complete("wo")[1].text)
  t.eq("Pair with this address", app.remote.complete("other")[1].detail)
end)

t.it("uses the invitation port independently of the local sharing port", function()
  local app = fixture()
  app.remote.setup { port = 9000 }
  app.code = "aaaa bbbb"
  app.remote.connect("work.example.ts.net")
  t.eq(4281, app.remote.computers()[1].port)
  app.remote.connect("desk:4321")
  t.eq(4321, app.remote.computers()[1].port)
end)

t.it("shows the reason a nested client could not connect", function()
  local app = fixture()
  app.code = "aaaa bbbb"
  app.answers["connect -- work"] = { code = 1, lines = { "naive: This computer is no longer paired" } }
  app.remote.connect("work")
  t.eq("This computer is no longer paired", app.notices[#app.notices])
end)

t.it("keeps names unique and recognizes a computer that paired again", function()
  local app = fixture()
  app.code = "x"
  app.remote.connect("one")
  app.answers["remote pair"].stdout = '{"key":"bb22","name":"work"}'
  app.remote.connect("two:5000")
  app.answers["remote pair"].stdout = '{"key":"aa11","name":"renamed"}'
  app.remote.connect("three")
  local rows = {}
  for i, item in ipairs(app.remote.computers()) do
    rows[i] = { item.name, item.address, item.port }
  end
  t.eq({ { "work-2", "two", 5000 }, { "work", "three", 4281 } }, rows)
end)

t.it("saves nothing when pairing fails or is cancelled", function()
  local app = fixture()
  app.remote.setup { auto_pair = false }
  app.remote.connect("work")
  t.eq({}, app.ran)
  app.code = "wrong"
  app.answers["remote pair"] = { code = 1, stdout = "", stderr = "naive: No answer\n" }
  app.remote.connect("work")
  t.eq("No answer", app.notices[#app.notices])
  t.eq(nil, app.files["/data/remote.json"])
end)

t.it("offers paired computers before the others on the network", function()
  local app = fixture {
    ["/data/remote.json"] = naive.json.encode {
      computers = {
        { name = "mine", transport = "tailscale", address = "attic.example.ts.net", port = 4281, key = "k" },
      },
    },
  }
  app.remote.connect()
  local rows = {}
  for i, item in ipairs(app.items) do
    rows[i] = item.label .. " " .. item.detail
  end
  t.eq({ "mine paired · tailscale · offline", "work not paired" }, rows)
end)

t.it("copies the transport even when the recipient uses a different default", function()
  local sender = fixture()
  sender.remote.share()
  local copied
  naive.clipboard.write = function(text)
    copied = text
  end
  sender.dialog.keys.n.c()
  t.eq(":connect tailscale:home.example.ts.net", copied)

  local receiver = fixture()
  receiver.remote.setup { transport = "iroh" }
  receiver.code = "aaaa bbbb"
  receiver.remote.connect(copied:match("^:connect (.+)$"))
  t.eq("tailscale", receiver.remote.computers()[1].transport)
end)

t.it("shares through the chosen transport and comes back after a restart", function()
  local app = fixture()
  app.remote.share()
  t.eq({
    "tailscale status --json",
    "/bin/naive remote serve --port 4281 --socket /tmp/naive.sock",
    "tailscale status --json",
    "tailscale serve --bg --tcp=4281 tcp://127.0.0.1:4281",
  }, app.ran)
  t.eq({ transport = "tailscale", port = 4281, socket = naive.socket, forwarded = true }, app.saved().sharing)
  assert(app.dialog)

  local again = fixture(app.files)
  naive.workspace.started:set(true)
  t.eq(app.ran, again.ran)
  again.pick = function(items)
    return items[1] == "Cancel" and items[2] or items[1].key and items[1] or items[2]
  end
  again.remote.share()
  t.eq({ type = "revoke", key = "k1" }, again.asked)
  again.forward = "127.0.0.1:4281"
  again.pick = function(items)
    return items[3]
  end
  again.remote.share()
  t.eq("tailscale serve --tcp=4281 off", again.ran[#again.ran])
  assert(again.killed and not again.remote.sharing())
  t.eq(nil, again.saved().sharing)
end)

t.it("asks the transport once per start and retries when it failed", function()
  local app, asked, broken = fixture(), 0, false
  local function register(remote)
    remote.register("pipe", {
      share = function()
        asked = asked + 1
        return not broken and "ticket" or error("offline", 0)
      end,
      connect = function() end,
    })
    remote.setup { transport = "pipe" }
  end
  register(app.remote)
  app.pick = function(items)
    return items[1]
  end
  app.remote.share()
  app.remote.share()
  t.eq(1, asked)

  broken = true
  local again = fixture(app.files)
  register(again.remote)
  naive.workspace.started:set(true)
  t.eq({ 2, "offline", false, true }, { asked, again.notices[1], again.remote.sharing(), again.killed })
  broken = false
  again.pick = app.pick
  again.remote.share()
  t.eq(3, asked)
  assert(again.dialog and not next(again.timers))
end)

t.it("stops when the network refuses and says what to do", function()
  local app = fixture()
  app.answers["tailscale serve"] =
    { stdout = "Visit https://login.tailscale.com/f/serve?node=x\n", stderr = "", error = "timed out" }
  app.remote.share()
  assert(app.notices[1]:find("login.tailscale.com/f/serve?node=x", 1, true))
  assert(app.killed and not app.remote.sharing())
  naive.socket = nil
  app.remote.share()
  assert(app.notices[2]:find("standalone"))
end)

t.it("lets a plugin add a transport and choose it", function()
  local app = fixture()
  app.remote.register("pipe", {
    share = function()
      return "ticket"
    end,
    connect = function(address)
      return { command = { "pipe", address }, env = { TOKEN = "s" } }
    end,
  })
  app.remote.setup { transport = "pipe", name = "Desk" }
  app.remote.share()
  assert(app.ran[1]:find("--name Desk", 1, true))
  app.code = "x"
  app.remote.connect("pipe:ticket")
  local target = naive.json.decode(app.remote.resolve(naive.json.encode { host = app.remote.computers()[1].address }))
  t.eq({ { "pipe", "ticket" }, { TOKEN = "s" } }, { target.command, target.env })
  t.eq("pipe", app.remote.computers()[1].transport)
end)

t.it("explains a broken transport or option when it is configured", function()
  local remote = fixture().remote
  for reason, action in pairs {
    ["needs connect"] = function()
      remote.register("half", { share = function() end })
    end,
    ["letters, digits"] = function()
      remote.register("a:b", {})
    end,
    ["unknown remote option: prot"] = function()
      remote.setup { prot = 1 }
    end,
    ["port must be a number"] = function()
      remote.setup { port = "1" }
    end,
  } do
    local ok, err = pcall(action)
    assert(not ok and err:find(reason, 1, true), err)
  end
end)

t.it("refuses remote sharing on the client and in the daemon handler", function()
  local app = fixture()
  naive.host.remote = true
  app.remote.share()
  assert(app.notices[1]:find("local computer"))
  naive.host.remote = false
  naive.bridge.remote = function()
    return true
  end
  local _, reason = naive.bridge.call("naive.remote.share", { action = "invite" })
  assert(reason:find("Only local clients"))
  t.eq({}, app.ran)
end)

t.it("does not restore sharing on another workspace in the same data directory", function()
  local app = fixture()
  app.remote.share()
  local other = fixture(app.files)
  naive.socket = "/tmp/other.sock"
  naive.workspace.started:set(true)
  t.eq({}, other.ran)
end)

local function removed_transport()
  local app = fixture {
    ["/data/remote.json"] = naive.json.encode {
      sharing = { transport = "removed", port = 9000, socket = "/tmp/naive.sock" },
    },
  }
  app.remote.setup { transport = "tailscale", port = 5000 }
  naive.workspace.started:set(true)
  assert(not app.remote.sharing() and not next(app.timers))
  return app
end

t.it("uses the configured transport and port when retrying a removed transport", function()
  local app = removed_transport()
  app.pick = function(items)
    return items[1]
  end
  app.remote.share()
  assert(app.dialog and app.remote.sharing())
  local saved = app.saved().sharing
  t.eq({ "tailscale", 5000 }, { saved.transport, saved.port })
end)

t.it("offers Stop sharing even when the saved transport was removed", function()
  local app = removed_transport()
  app.pick = function(items)
    return items[#items]
  end
  app.remote.share()
  t.eq("Stop sharing", app.items[#app.items][1])
  assert(not app.saved().sharing and #app.ran == 0)
end)

t.it("stops its gateway even if the sharing record disappeared or changed owners", function()
  for _, other in ipairs { false, true } do
    local app = fixture()
    app.remote.share()
    assert(app.remote.sharing())
    local file = "/data/remote.json"
    local saved = app.saved()
    saved.sharing.socket = "/tmp/other.sock"
    local replacement = other and naive.json.encode(saved) or nil
    app.files[file] = replacement
    app.forward = "127.0.0.1:4281"
    app.pick = function(items)
      return items[#items]
    end
    app.remote.share()
    assert(app.killed and not app.remote.sharing())
    t.eq(replacement, app.files[file])
    t.eq("127.0.0.1:4281", app.forward)
  end
end)

local function network(app)
  app.answers["tailscale status"].stdout = naive.json.encode {
    BackendState = "Running",
    Self = { DNSName = "home.", TailscaleIPs = { "100.64.1.1" }, UserID = 17 },
    Peer = { a = { DNSName = "work.example.ts.net.", TailscaleIPs = { "100.64.1.2" }, UserID = 17 } },
  }
end

t.it("authorizes only the direct untagged peer of the same Tailscale user", function()
  local app = fixture()
  network(app)
  local peer = "100.64.1.2:4578"
  local answer = { code = 0, stderr = "" }
  app.answers["tailscale whois --json " .. peer] = answer
  local function check(user, fields)
    fields.Addresses = { "100.64.1.2/32" }
    answer.stdout = naive.json.encode { Node = fields, UserProfile = { ID = user } }
    return require("naive.remote.tailscale").authorize(peer)
  end
  app.remote.share()
  assert(app.ran[3]:find("--bind 100.64.1.1 --authorize", 1, true))
  assert(check(17, { Tags = {} }))
  app.say { type = "pair_request", id = 42, peer = peer }
  naive.sleep()
  t.eq({ type = "pair_decision", id = 42, allow = true }, app.asked)
  assert(not check(19, {}) and not check(0, {}) and not check("17", {}))
  assert(not check(17, { Tags = { "tag:dev" } }))
  assert(not check(17, { Sharer = 19 }) and not check(17, { ShareeNode = true }))
  assert(not check(17, { AltSharerUserID = 19 }))
  local transport = require("naive.remote.tailscale")
  answer.stdout = "bad"
  assert(not transport.authorize(peer))
  answer.error = "timeout"
  assert(not check(17, {}))
end)

t.it("disables approval on opt-out and on loopback fallback", function()
  for _, fallback in ipairs { false, true } do
    local app = fixture()
    network(app)
    app.remote.setup { auto_pair = fallback }
    app.bind_error = fallback
    app.remote.share()
    assert(app.dialog and not app.notices[1])
    if fallback then
      assert(app.ran[3]:find("--authorize", 1, true))
      t.eq("/bin/naive remote serve --port 4281 --socket /tmp/naive.sock", app.ran[4])
      assert(app.ran[6]:find("tailscale serve --bg", 1, true))
    else
      assert(not app.ran[3]:find("--authorize", 1, true))
    end
  end
end)

local function local_client(files)
  naive.role = "client"
  local app = fixture(files)
  network(app)
  app.dials = {}
  naive.hosts.connect = function(target, done)
    table.insert(app.dials, target)
    app.reply = function(ok, reason)
      if ok then
        t.host.hosts.changed("work", "Work")
        naive.sleep()
      end
      done(ok, reason)
    end
  end
  naive.hosts.list = function()
    return app.online and { { name = "work" } } or {}
  end
  naive.hosts.disconnect = function(name)
    app.left = name
  end
  function app.drop(reason)
    app.online = false
    t.host.hosts.changed("work", nil, reason)
    naive.sleep()
  end
  function app.key(key)
    app.remote.connect()
    for _, action in ipairs(app.select.actions) do
      if action.key == key then
        return action.run(app.items[1])
      end
    end
    error("missing action")
  end
  return app
end

t.it("offers direct TCP and a command for the same Tailscale destination", function()
  fixture()
  local transport = require("naive.remote.tailscale")
  for address, endpoint in pairs {
    ["100.64.1.2"] = "100.64.1.2:5000",
    ["work.example.ts.net"] = "work.example.ts.net:5000",
    ["fd7a:115c:a1e0::1"] = "[fd7a:115c:a1e0::1]:5000",
  } do
    t.eq({ tcp = endpoint, command = { "tailscale", "nc", address, "5000" } }, transport.connect(address, 5000))
  end
end)

t.it("pairs and mounts through a TCP-only plugin", function()
  local app = local_client()
  app.remote.register("direct", {
    share = function()
      return "desk"
    end,
    connect = function(_, port)
      return { tcp = "127.0.0.1:" .. port }
    end,
  })
  app.code = "abcd"
  app.remote.connect("direct:desk")
  local tcp = "127.0.0.1:4281"
  t.eq({ tcp = tcp, code = "abcd" }, naive.json.decode(app.options.stdin))
  t.eq({ name = "work", key = "aa11", tcp = tcp }, app.dials[1])
  t.eq(app.dials[1], naive.json.decode(app.remote.resolve(naive.json.encode { host = "work" })))
end)

t.it("pins the approved host and mounts it without a prompt", function()
  local app = local_client()
  app.remote.connect("work")
  t.eq("/bin/naive remote pair --auto", app.ran[2])
  local invitation = naive.json.decode(app.options.stdin)
  t.eq(nil, invitation.tcp)
  t.eq("work:4281", app.dials[1].tcp)
  t.eq({ "tailscale", "nc", "100.64.1.2", "4281" }, invitation.command)
  t.eq("Pairing with work…", app.notices[1])
  t.eq(app.notices[1], app.closed)
  t.eq({ 0, "aa11", "Paired with work" }, { #app.prompts, app.dials[1].key, app.notices[2] })
  app.online = true
  app.reply(true)
  assert(app.saved().mounted.aa11)
  app.remote.disconnect("work")
  app.drop("Disconnected")
  t.eq("work", app.left)
  assert(not app.saved().mounted and not next(app.timers))
end)

t.it("prompts only for the code refusal and cancels an in-flight mount", function()
  local app = local_client()
  app.auto = { code = 1, stderr = "naive: Connection refused\n" }
  app.remote.connect("work")
  t.eq({ 0, "Connection refused" }, { #app.prompts, app.notices[2] })
  t.eq("Pairing with work…", app.closed)
  app.auto.stderr = "naive: Pairing code required\n"
  app.code = "code"
  app.remote.connect("work")
  t.eq({ 1, "code" }, { #app.prompts, naive.json.decode(app.options.stdin).code })
  app.key("<C-d>")
  assert(app.items[1].detail:find("connecting…") and app.left == "work")
  app.reply(false, "Disconnected")
  assert(not app.saved().mounted and not next(app.timers))
end)

local function restored()
  local app = local_client {
    ["/data/remote.json"] = naive.json.encode {
      computers = { { name = "work", key = "k", transport = "tailscale", address = "work", port = 4281 } },
      mounted = { k = true },
    },
  }
  t.host.bridge.attach(function() end)
  naive.sleep()
  t.eq("k", app.dials[1].key)
  return app
end

t.it("stops restoring a saved mount when the plugin supplies no route", function()
  local app = restored()
  app.reply(false, "offline")
  require("naive.remote.tailscale").connect = function()
    return { tcp = "  ", command = {} }
  end
  app.tick(2000)
  t.eq(1, #app.dials)
  assert(app.notices[1]:find("must supply a TCP address or command", 1, true))
  assert(not next(app.timers) and not app.saved().mounted)
end)

t.it("restores quietly, backs off, retries on Enter and resets after a stable connection", function()
  local app = restored()
  for _, ms in ipairs { 2000, 5000, 15000, 30000, 30000 } do
    app.reply(false, "offline")
    local timer, delay = next(app.timers)
    t.eq(ms, delay)
    app.timers[timer] = nil
    timer()
  end
  t.eq({ 6, 0 }, { #app.dials, #app.notices })
  local now = 100
  os.time = function()
    return now
  end
  app.reply(true)
  app.drop("offline")
  app.tick(30000)
  app.reply(true)
  now = now + 20
  app.drop("offline")
  local _, delay = next(app.timers)
  t.eq(2000, delay)
  app.pick = function(items)
    return items[1]
  end
  app.remote.connect()
  assert(app.items[1].detail:find("reconnecting…"))
  assert(not next(app.timers) and #app.dials == 8)
  app.reply(false, "offline")
  t.host.bridge.attach(nil)
  assert(not next(app.timers) and app.saved().mounted.k)
end)

t.it("keeps a saved mount after a local TCP denial and stops on a remote refusal", function()
  local app = restored()
  app.reply(false, "TCP work:4281 · Local network access denied")
  assert(app.saved().mounted.k)
  app.tick(2000)
  t.eq(2, #app.dials)
  app.reply(false, "Permission denied")
  assert(not next(app.timers) and not app.saved().mounted)
end)

t.it("stops retries on revoked access, a changed key or a protocol mismatch", function()
  for _, reason in ipairs {
    "Unknown transport · pipe",
    "Duplicate session UUID",
    "no longer paired",
    "Another computer answered",
    "Incompatible Naive workspace",
    "A different version of Naive",
  } do
    local app = restored()
    app.reply(false, reason)
    assert(not next(app.timers) and not app.saved().mounted)
    t.eq("work · " .. reason, app.notices[1])
    app.remote.connect()
    assert(app.items[1].detail:find(reason, 1, true))
  end
end)

t.it("cancels pending retries on disconnect and forget", function()
  for _, key in ipairs { "<C-d>", "<C-x>" } do
    local app = restored()
    app.reply(false, "offline")
    local stale = next(app.timers)
    app.key(key)
    stale()
    assert(not next(app.timers) and not app.saved().mounted)
    t.eq(1, #app.dials)
    t.eq(key == "<C-d>" and 1 or 0, #app.remote.computers())
  end
end)

t.it("rejects the sharing host even when whois confirms the same owner", function()
  local app = fixture()
  network(app)
  app.answers["tailscale whois"] = {
    code = 0,
    stderr = "",
    stdout = naive.json.encode { Node = { Addresses = { "100.64.1.1/32" } }, UserProfile = { ID = 17 } },
  }
  assert(not require("naive.remote.tailscale").authorize("100.64.1.1:5000"))
end)

t.it("reports a live loss once while startup and retries stay quiet", function()
  local app = restored()
  app.reply(false, "offline")
  app.tick(2000)
  app.reply(true)
  t.eq({}, app.notices)
  app.drop("lost connection")
  app.tick(5000)
  app.reply(false, "network unavailable")
  app.remote.connect()
  assert(app.items[1].detail:find("network unavailable", 1, true))
  app.tick(15000)
  app.reply(false, "timeout")
  t.eq({ "Disconnected from work, reconnecting…" }, app.notices)
end)

t.it("rechecks mount intent and pairing before retrying from another client", function()
  for _, field in ipairs { "mounted", "computers" } do
    local app = restored()
    app.reply(false, "offline")
    local saved = app.saved()
    saved[field] = nil
    app.files["/data/remote.json"] = naive.json.encode(saved)
    app.tick(2000)
    assert(not next(app.timers) and #app.dials == 1)
    t.eq(0, #app.remote.complete_disconnect(""))
  end
end)

t.it("connects on the first Enter after another client unmounted the computer", function()
  local app = restored()
  app.reply(false, "offline")
  local saved = app.saved()
  saved.mounted = nil
  app.files["/data/remote.json"] = naive.json.encode(saved)
  app.pick = function(items)
    return items[1]
  end
  app.remote.connect()
  assert(app.items[1].detail:find("reconnecting…"))
  t.eq(2, #app.dials)
  app.reply(true)
  assert(app.saved().mounted.k and not next(app.timers))
end)

local function sharing(forwarded)
  return fixture {
    ["/data/remote.json"] = naive.json.encode {
      sharing = { transport = "tailscale", socket = "/tmp/naive.sock", port = 4281, forwarded = forwarded },
    },
  }
end

t.it("restores sharing once Tailscale finishes starting and cancels on Stop", function()
  for _, stop in ipairs { false, true } do
    local app = sharing()
    app.answers["tailscale status"].stdout = '{"BackendState":"Starting"}'
    naive.workspace.started:set(true)
    assert(not app.remote.sharing())
    app.tick(2000)
    network(app)
    if stop then
      app.pick = function(items)
        return items[#items]
      end
      app.remote.share()
      assert(not app.saved().sharing and not app.remote.sharing())
    else
      app.tick(5000)
      assert(app.remote.sharing() and app.saved().sharing.forwarded == false)
    end
    assert(not next(app.timers))
  end
end)

t.it("removes only Naive's matching forwarding rule on upgrade, rebind and stop", function()
  for _, previous in ipairs { "legacy", "forwarded", "unrelated", "absent" } do
    local app = sharing(previous == "forwarded" or nil)
    network(app)
    local ours = previous == "legacy" or previous == "forwarded"
    if ours then
      app.forward = "127.0.0.1:4281"
    end
    if previous == "unrelated" then
      app.forward = "127.0.0.1:9000"
    end
    naive.workspace.started:set(true)
    assert(app.remote.sharing())
    if ours then
      t.eq("tailscale serve --tcp=4281 off", app.ran[3])
    end
    assert(app.ran[ours and 4 or 3]:find("--bind 100.64.1.1", 1, true))
    assert(app.saved().sharing.forwarded == false)
    if previous == "legacy" then
      app.forward = "127.0.0.1:4281"
    end
    app.pick = function(items)
      return items[#items]
    end
    app.remote.share()
    t.eq(previous == "unrelated" and "127.0.0.1:9000" or nil, app.forward)
    assert(not app.saved().sharing)
  end
end)

t.it("starts a fresh direct gateway after failed publication", function()
  local app = sharing()
  network(app)
  local way = require("naive.remote.tailscale")
  local publish = way.share
  way.share = function()
    error("offline", 0)
  end
  naive.workspace.started:set(true)
  assert(app.killed and not app.remote.sharing())
  way.share = publish
  app.tick(2000)
  assert(app.remote.sharing())
  local starts = 0
  for _, command in ipairs(app.ran) do
    if command:find("--bind 100.64.1.1", 1, true) then
      starts = starts + 1
    end
    assert(not command:find("serve --bg", 1, true))
  end
  t.eq(2, starts)
end)

t.it("explains which key was blocked and when to remove a lost Tailscale device", function()
  for _, auto in ipairs { true, false } do
    local app = fixture()
    network(app)
    app.remote.setup { auto_pair = auto }
    app.remote.share()
    app.pick = function(items)
      return items[1].key and items[1] or items[2]
    end
    app.remote.share()
    t.eq("Blocked the key for laptop." .. (auto and " Remove a lost device from Tailscale too." or ""), app.notices[1])
  end
end)

t.it("scopes the client-side paired listener under the remote client scope", function()
  local app = fixture()
  network(app)
  local closed = 0
  local real_is_open = naive.ui.is_open
  local real_close = naive.ui.close
  naive.ui.is_open = function(d)
    return d ~= nil and d == app.dialog
  end
  naive.ui.close = function()
    closed = closed + 1
  end
  local ok, err = pcall(function()
    app.remote.share()
    assert(app.dialog ~= nil)
    naive.bridge.emit("naive.remote.paired")
    t.eq(1, closed)
    naive.scope("remote", { clear = true, role = "client" })
    app.remote.share()
    assert(app.dialog ~= nil)
    naive.bridge.emit("naive.remote.paired")
    t.eq(1, closed)
  end)
  naive.ui.is_open = real_is_open
  naive.ui.close = real_close
  assert(ok, err)
end)
