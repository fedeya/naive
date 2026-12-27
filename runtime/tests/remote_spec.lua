local t = require("test")

local host = { DNSName = "work.example.ts.net.", OS = "linux", Online = true }

---Run the plugin against fake programs and dialogs.
local function fixture(files)
  local dir = "/data"
  naive.fs.lock = function()
    return setmetatable({}, { __close = function() end })
  end
  local api = { ran = {}, notices = {}, prompts = {}, files = files or {}, answers = {} }
  local deferred = {}
  naive.executable, naive.socket = "/bin/naive", "/tmp/naive.sock"
  naive.defer = function(ms, fn)
    if ms == 0 then
      deferred[#deferred + 1] = fn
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
  naive.ui.select = function(items)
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
      say { type = "ready" }
      return process
    end
    api.options = opts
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
  naive.bridge = require("naive.bridge")
  naive.config_args = {}
  api.remote = require("naive.remote")
  function api.saved()
    return naive.json.decode(api.files[dir .. "/remote.json"])
  end
  return api
end

t.it("pairs once and then opens the computer by name", function()
  local app = fixture()
  app.code = "aaaa bbbb"
  app.remote.connect(" work.example.ts.net ")
  local target = naive.json.decode(app.remote.resolve(naive.json.encode { host = app.remote.computers()[1].address }))
  t.eq({ "/bin/naive remote pair", "/bin/naive connect -- work" }, app.ran)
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
  t.eq("This computer is no longer paired", app.notices[1])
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
  t.eq({ "mine tailscale · offline", "work not paired" }, rows)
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
    "/bin/naive remote serve --port 4281 --socket /tmp/naive.sock",
    "tailscale serve --bg --tcp=4281 tcp://127.0.0.1:4281",
    "tailscale status --json",
  }, app.ran)
  t.eq({ transport = "tailscale", port = 4281, socket = naive.socket }, app.saved().sharing)
  assert(app.dialog)

  local again = fixture(app.files)
  naive.dispatch("workspace.start")
  t.eq(app.ran, again.ran)
  again.pick = function(items)
    return items[1] == "Cancel" and items[2] or items[1].key and items[1] or items[2]
  end
  again.remote.share()
  t.eq({ type = "revoke", key = "k1" }, again.asked)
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
  naive.dispatch("workspace.start")
  t.eq({ 2, "offline", true }, { asked, again.notices[1], again.remote.sharing() })
  broken = false
  again.pick = app.pick
  again.remote.share()
  t.eq(3, asked)
  assert(again.dialog)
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
  naive.dispatch("workspace.start")
  t.eq({}, other.ran)
end)
