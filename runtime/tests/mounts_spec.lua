local t = require("test")

local queue, sent = {}, {}

---Run what was deferred, including what that defers.
local function flush()
  while #queue > 0 do
    table.remove(queue, 1)()
  end
end

---Load the modules of a client whose daemons are this spec.
---@return fun(message: table, host?: string) receive
local function client()
  naive.role = "client"
  queue, sent = {}, {}
  naive.defer = function(ms, fn)
    if ms == 0 then
      queue[#queue + 1] = fn
    end
  end
  naive.ui.redraw = function() end
  package.loaded["naive.bridge"] = nil
  naive.bridge = require("naive.bridge")(t.host)
  package.loaded["naive.bridge"] = naive.bridge
  local receive = t.host.bridge.attach(function(message, host)
    sent[#sent + 1] = { host = host, message = message }
  end)
  return function(message, host)
    receive(message, nil, host)
    flush()
  end
end

---@param method string
---@param host? string
local function request(method, host)
  for i, entry in ipairs(sent) do
    if entry.message.method == method and entry.host == host then
      table.remove(sent, i)
      return entry.message
    end
  end
end

t.describe("Shared state", function()
  t.it("mirrors each computer until it disconnects", function()
    local receive = client()
    local heard = {}
    local state = naive.bridge.shared("demo", function(key, value, host)
      heard[#heard + 1] = { host or "local", key, value }
    end)
    local changes = {}
    local stop = naive.state.watch(function() return state.get("a", "studio") end, function(value)
      changes[#changes + 1] = value or "gone"
    end)
    receive { type = "reply", id = request("demo").id, payload = { { key = "a", value = 1 } } }
    t.eq(nil, request("demo", "studio"))

    t.host.hosts.changed("studio", "Studio")
    receive({ type = "reply", id = request("demo", "studio").id, payload = { { key = "a", value = 2 } } }, "studio")
    receive({ type = "event", topic = "demo", payload = { key = "b", value = 3 } }, "studio")
    t.eq({ 1, 2, nil, 3 }, { state.get("a"), state.get("a", "studio"), state.get("b"), state.get("b", "studio") })
    t.eq({ { "local", "a", 1 }, { "studio", "a", 2 }, { "studio", "b", 3 } }, heard)

    assert(naive.hosts.connections:get().studio)
    heard = {}
    t.host.hosts.changed("studio", nil, "Disconnected")
    t.eq({ 1, nil }, { state.get("a"), state.get("a", "studio") })
    flush()
    stop()
    assert(not naive.hosts.connections:get().studio)
    t.eq({ 2, "gone" }, changes)
    table.sort(heard, function(a, b)
      return a[2] < b[2]
    end)
    t.eq({ { "studio", "a" }, { "studio", "b" } }, heard)
  end)

  t.it("loads a computer again after it comes back and ignores the old answer", function()
    local receive = client()
    local state = naive.bridge.shared("demo")
    t.host.hosts.changed("studio", "Studio")
    local old = request("demo", "studio")
    t.host.hosts.changed("studio", nil, "Lost")
    t.host.hosts.changed("studio", "Studio")
    receive({ type = "reply", id = request("demo", "studio").id, payload = { { key = "a", value = "new" } } }, "studio")
    receive({ type = "reply", id = old.id, payload = { { key = "a", value = "old" } } }, "studio")
    t.eq("new", state.get("a", "studio"))
  end)

  t.it("starts with every computer that is already mounted", function()
    client()
    t.host.hosts.changed("studio", "Studio")
    naive.bridge.shared("late")
    assert(request("late") and request("late", "studio"))
  end)

  t.it("hears any computer only where a listener asks for it", function()
    local receive = client()
    local heard = {}
    naive.bridge.on("demo.topic", function(_, host)
      heard[#heard + 1] = "primary " .. tostring(host)
    end)
    local stop = naive.bridge.on("demo.topic", function(_, host)
      heard[#heard + 1] = "any " .. tostring(host)
    end, { host = true })
    t.host.hosts.changed("studio", "Studio")
    receive { type = "event", topic = "demo.topic" }
    receive({ type = "event", topic = "demo.topic" }, "studio")
    stop()
    receive({ type = "event", topic = "demo.topic" }, "studio")
    t.eq({ "primary nil", "any nil", "any studio" }, heard)
  end)
end)

t.it("answers a checkout approval on the computer that asked", function()
  local receive = client()
  package.loaded["naive.checkouts"] = nil
  local checkouts = require("naive.checkouts")
  t.host.hosts.changed("studio", "Studio")
  local question = { id = 7, title = "Trust hooks?", actions = { { id = "yes", label = "Yes" } } }
  receive(
    { type = "event", topic = "checkouts.approvals", payload = { key = "same-uuid", value = question } },
    "studio"
  )
  local here = { id = 1, uuid = "same-uuid", status = "preparing" }
  local there = { id = 2, uuid = "same-uuid", status = "preparing", host = "studio" }
  t.eq(nil, checkouts.pending(here))
  local item = checkouts.pending(there)
  t.eq({ 2, "Trust hooks?" }, { item.session, item.title })
  naive.task._invoke(item.open, 1)
  t.eq(nil, request("checkouts.answer"))
  t.eq({ session = "same-uuid", approval = 7, index = 1 }, request("checkouts.answer", "studio").payload)
  t.host.hosts.changed("studio", nil, "Disconnected")
  t.eq(nil, checkouts.pending(there))
end)

t.it("asks the computer of a session to work in the project directory", function()
  client()
  package.loaded["naive.checkouts"] = nil
  local checkouts = require("naive.checkouts")
  t.host.hosts.changed("studio", "Studio")
  naive.sessions.list = function()
    return { { id = 2, uuid = "s2", active = true, host = "studio" } }
  end
  naive.task._invoke(checkouts.here)
  t.eq(nil, request("checkouts.here"))
  t.eq("s2", request("checkouts.here", "studio").payload)
end)

t.describe("Links", function()
  local links = require("naive.links")
  local host, notice, opened, inspected, mounted
  local function prepare(code)
    naive.role = "client"
    mounted = true
    naive.hosts.list = function()
      return { { label = "local" }, mounted and { name = "studio", label = "Studio" } or nil }
    end
    notice, opened, inspected = nil, {}, {}
    naive.sessions.list = function()
      return { { id = 1, active = true, host = host } }
    end
    naive.projects.current = function()
      return "/work"
    end
    naive.notify = function(text)
      notice = text
    end
    naive.host.system = function(argv, opts)
      if argv[3]:find("head -c", 1, true) then
        inspected[#inspected + 1] = (opts.host or "local") .. ":" .. argv[5]
        return { code = code or 0, stdout = "text" }
      end
      return { code = 0, stdout = "" }
    end
    naive.system = function(argv)
      opened[#opened + 1] = table.concat(argv, " ")
      return { code = 0, stdout = "Darwin\n", stderr = "" }
    end
    naive.terminals.list = function()
      return {}
    end
    naive.after_action = function(run)
      run()
    end
    naive.terminals.open = function(opts)
      opened[#opened + 1] = (opts.host or "local") .. ":" .. opts.command[#opts.command]
    end
    require("naive.editor").command = "nvim"
  end

  t.it("opens a file of each session where it is", function()
    host = nil
    prepare()
    links.open("/work/main.lua")
    t.eq({ { "local:/work/main.lua" }, { "local:/work/main.lua" }, nil }, { inspected, opened, notice })
    host = "studio"
    prepare()
    links.open("/work/main.lua")
    t.eq({ { "studio:/work/main.lua" }, { "studio:/work/main.lua" }, nil }, { inspected, opened, notice })
  end)

  t.it("never opens a local file for one of another computer", function()
    host = "studio"
    prepare(4)
    links.open("/work/shot.png")
    t.eq({}, opened)
    t.eq("This file is on studio · /work/shot.png", notice)
    host = nil
    prepare(4)
    links.open("/work/shot.png")
    t.eq("open /work/shot.png", opened[#opened])
    t.eq(nil, notice)
  end)

  t.it("follows the computer that the caller names over the active session", function()
    host = nil
    prepare(4)
    links.open("/work/shot.png", { host = "studio" })
    t.eq({ { "studio:/work/shot.png" }, {} }, { inspected, opened })
    t.eq("This file is on studio · /work/shot.png", notice)
    host = "studio"
    prepare()
    links.open("/work/main.lua", { host = false })
    t.eq({ { "local:/work/main.lua" }, { "local:/work/main.lua" } }, { inspected, opened })
  end)

  t.it("starts any editor in a directory of the computer that has the file", function()
    local cwd
    local function open(from, path, to)
      host = from
      prepare()
      require("naive.editor").command = "vim"
      naive.terminals.open = function(opts)
        cwd = { opts.host, opts.cwd }
      end
      links.open(path, { host = to })
      return cwd
    end
    t.eq({ "studio", "/srv/app" }, open(nil, "/srv/app/main.lua", "studio"))
    t.eq({ false, "/notes" }, open("studio", "/notes/plan.md", false))
    t.eq({ "studio", "/" }, open(nil, "/main.lua", "studio"))
    t.eq({ "studio", "/work" }, open("studio", "/work/src/main.lua", "studio"))
  end)

  t.it("keeps the links of a picker on the computer that they came from", function()
    local choose
    local function pick()
      prepare(4)
      naive.sessions.list = function(filter)
        if filter and filter.id == 2 then
          return { { id = 2, host = "studio" } }
        end
        return { { id = mounted and 2 or 1, active = true, host = mounted and "studio" or nil } }
      end
      naive.windows.session = function()
        return 2
      end
      naive.sessions.turns = function()
        return { { items = { { kind = "message", text = "/work/shot.png https://a.test" } } } }
      end
      naive.ui.select = function(_, _, done)
        choose = done
      end
      links.pick()
    end
    pick()
    choose("/work/shot.png")
    t.eq({ { "studio:/work/shot.png" }, {} }, { inspected, opened })
    pick()
    mounted = false
    choose("/work/shot.png")
    t.eq({ {}, {} }, { inspected, opened })
    t.eq("studio is not connected · /work/shot.png", notice)
    choose("https://a.test")
    t.eq("open https://a.test", opened[#opened])
  end)

  t.it("does not fall back to this computer when the other one leaves while a link opens", function()
    host = "studio"
    prepare()
    naive.host.system = function()
      host, mounted = nil, false
      return { code = 1, stdout = "", error = "The connection was lost" }
    end
    links.register(function()
      naive.host.system()
    end)
    links.open("/work/shot.png")
    t.eq({}, opened)
    t.eq("This file is on studio · /work/shot.png", notice)
  end)
end)

t.it("says which computer a notice comes from and drops its progress on disconnect", function()
  local receive = client()
  package.loaded["naive.notifications"] = nil
  local shown, closed = {}, {}
  local notifications = require("naive.notifications")
  assert(notifications)
  naive.notify = function(text, opts)
    shown[#shown + 1] = text
    return {
      duration = opts and opts.duration or 0,
      close = function()
        closed[#closed + 1] = text
      end,
    }
  end
  t.host.hosts.changed("studio", "Studio")
  flush()
  local function notify(id, content, host)
    receive({ type = "event", topic = "naive.notify", payload = { id = id, content = content } }, host)
  end
  notify(1, "Fetching")
  notify(1, "Fetching", "studio")
  t.eq({ "Fetching", "studio · Fetching" }, shown)
  receive({ type = "event", topic = "naive.notify", payload = { id = 1, close = true } }, nil)
  t.eq({ "Fetching" }, closed)
  t.host.hosts.changed("studio", "Studio")
  flush()
  t.host.hosts.changed("studio", nil)
  flush()
  t.eq({ "Fetching", "studio · Fetching" }, closed)
end)

t.it("reports a finished turn for the session of the computer that sent it", function()
  local receive = client()
  t.host.hosts.changed("studio", "Studio")
  local here = { id = 1, uuid = "same" }
  local there = { id = 2, uuid = "same", host = "studio" }
  naive.sessions.list = function(filter)
    return filter and filter.uuid == "same" and { here, there } or {}
  end
  package.loaded["naive.idle"] = nil
  require("naive.idle")
  local heard = {}
  naive.sessions.events.idle:on(function(event)
    heard[#heard + 1] = event.session.id
  end)
  local event = { type = "event", topic = "session.idle", payload = { session = "same", outcome = "completed" } }
  receive(event, "studio")
  receive(event)
  t.eq({ 2, 1 }, heard)
  there = nil
  receive(event, "studio")
  t.eq({ 2, 1 }, heard)
end)

t.describe("Connecting", function()
  local remote, notices, requests, files, prompts, picker, focused, created, sessions
  local function prepare()
    client()
    notices, requests, prompts, focused, created = {}, {}, {}, nil, nil
    sessions = {}
    files = {
      computers = { { name = "studio", transport = "pipe", address = "one", port = 4281, key = "k1" } },
    }
    package.loaded["naive.remote"] = nil
    remote = require("naive.remote")
    remote.register("pipe", {
      share = function() end,
      connect = function(address, port)
        return { command = { "pipe", address, tostring(port) }, env = { TOKEN = "t" } }
      end,
    })
    remote.setup { transport = "pipe" }
    naive.executable = "/bin/naive"
    package.loaded["naive.paths"] = {
      data = function()
        return "/data"
      end,
    }
    io.open = function(_, mode)
      return setmetatable({
        read = function()
          return naive.json.encode(files)
        end,
        write = function(self, text)
          assert(mode == "wb")
          files = naive.json.decode(text)
          return self
        end,
        close = function()
          return true
        end,
      }, { __close = function() end })
    end
    os.rename = function()
      return true
    end
    naive.fs.lock = function()
      return setmetatable({}, { __close = function() end })
    end
    naive.notify = function(text)
      notices[#notices + 1] = text
      return { close = function() end }
    end
    naive.ui.input = function(prompt)
      prompts[#prompts + 1] = prompt
      return "aaaa bbbb"
    end
    naive.ui.select = function(items, opts)
      picker = { items = items, opts = opts }
    end
    naive.system = function(argv)
      requests[#requests + 1] = table.concat(argv, " ")
      return { code = 0, stdout = '{"key":"k2","name":"lab"}', stderr = "" }
    end
    naive.sessions.list = function()
      return sessions
    end
    naive.sessions.focus = function(id)
      focused = id
    end
    require("naive.pickers").new_session = function(_, _, _, host)
      created = host
    end
  end
  local function connect(text)
    naive.task._invoke(remote.connect, text)
  end
  local function disconnect(text)
    naive.task._invoke(remote.disconnect, text)
  end

  t.it("mounts a paired computer next to this one", function()
    prepare()
    connect("studio")
    t.eq({}, requests)
    local target = t.host.hosts.drain()[1]
    t.eq("studio", target.name)
    t.eq({
      name = "studio",
      key = "k1",
      command = { "pipe", "one", "4281" },
      env = { TOKEN = "t" },
    }, target.target)
    connect("studio")
    t.eq({ "Connecting to studio", "Already connecting to studio" }, notices)
    sessions = { { id = 4, host = "studio" }, { id = 5 } }
    t.host.hosts.changed("studio", "Studio")
    flush()
    t.eq("Connected to studio · 1 session", notices[3])
    t.eq(nil, focused)
  end)

  t.it("pairs first and mounts what it paired", function()
    prepare()
    connect("two")
    t.eq({ "Code that :share shows on two" }, prompts)
    t.eq({ "/bin/naive remote pair" }, requests)
    t.eq("k2", t.host.hosts.drain()[1].target.key)
    t.eq(2, #files.computers)
  end)

  t.it("goes to the last session of a computer that is already mounted", function()
    prepare()
    t.host.hosts.changed("studio", "Studio")
    flush()
    connect("studio")
    t.eq("studio", created)
    sessions = {
      { id = 3, visited = 9, updated_at = 9 },
      { id = 4, host = "studio", visited = 1, updated_at = 1 },
      { id = 5, host = "studio", visited = 0, updated_at = 5 },
    }
    connect("studio")
    t.eq(4, focused)
    t.eq(0, #t.host.hosts.drain())
  end)

  t.it("retries after a failure without a second notice", function()
    prepare()
    connect("studio")
    t.host.hosts.drain()
    t.host.hosts.changed("studio", nil, "Connection refused")
    flush()
    t.eq({ "Connecting to studio", "studio · Connection refused" }, notices)
    connect("studio")
    t.eq("studio", t.host.hosts.drain()[1].name)
  end)

  t.it("stops a connection that is still being made", function()
    prepare()
    connect("studio")
    t.host.hosts.drain()
    disconnect()
    t.eq({ name = "studio" }, t.host.hosts.drain()[1])
    t.eq("Stopped connecting to studio", notices[2])
    t.host.hosts.changed("studio", nil, "Disconnected")
    flush()
    disconnect("studio")
    t.eq("Not connected to studio", notices[3])
  end)

  ---@param computer table
  local function forget(computer)
    connect()
    for _, action in ipairs(picker.opts.actions) do
      if action.desc == "forget" then
        action.run { computer = computer, label = computer.name }
      end
    end
  end

  t.it("stops connecting to a computer that is forgotten", function()
    prepare()
    connect("studio")
    t.host.hosts.drain()
    forget(files.computers[1])
    t.eq({ name = "studio" }, t.host.hosts.drain()[1])
    t.host.hosts.changed("studio", "Studio")
    flush()
    for _, notice in ipairs(notices) do
      assert(not notice:find("Connected to", 1, true), notice)
    end
  end)

  t.it("never dials a computer that is forgotten while its transport looks for it", function()
    prepare()
    local found
    remote.register("pipe", {
      share = function() end,
      connect = function()
        return naive.task.wait(function(done)
          found = done
        end)
      end,
    })
    connect("studio")
    forget(files.computers[1])
    found { command = { "pipe" } }
    flush()
    t.eq({}, t.host.hosts.drain())
    disconnect()
    t.eq("No other computer is connected", notices[#notices])
  end)

  t.it("keeps the name of this computer for this computer", function()
    prepare()
    local ok, reason = pcall(naive.hosts.connect, { name = "local", key = "k", command = { "pipe" } })
    assert(not ok and tostring(reason):find("always names this computer"), reason)
    files.computers[1].name = "local"
    t.eq("local-2", remote.computers()[1].name)
    naive.system = function()
      return { code = 0, stdout = '{"key":"k2","name":"local"}', stderr = "" }
    end
    connect("two")
    t.eq("local-3", t.host.hosts.drain()[1].name)
  end)

  t.it("shows mounted computers in the picker with an action to disconnect", function()
    prepare()
    t.host.hosts.changed("studio", "Studio")
    flush()
    connect()
    local item = picker.items[1]
    t.eq({ "studio", "mounted · pipe", true }, { picker.opts.format_item(item) })
    local actions = {}
    for _, action in ipairs(picker.opts.actions) do
      actions[action.desc] = action.run
    end
    actions.disconnect(item)
    t.eq({ name = "studio" }, t.host.hosts.drain()[1])
    actions.forget(item)
    t.eq({ name = "studio" }, t.host.hosts.drain()[1])
    t.eq(nil, files.computers)
  end)

  t.it("disconnects the only computer, the one named or the one chosen", function()
    prepare()
    disconnect()
    t.eq("No other computer is connected", notices[1])
    t.host.hosts.changed("studio", "Studio")
    flush()
    disconnect("lab")
    t.eq("Not connected to lab", notices[2])
    t.eq(0, #t.host.hosts.drain())
    disconnect()
    t.eq({ name = "studio" }, t.host.hosts.drain()[1])
    t.host.hosts.changed("lab", "Lab")
    flush()
    picker = nil
    disconnect()
    t.eq({ "lab", "studio" }, picker.items)
    t.eq(0, #t.host.hosts.drain())
    disconnect("lab")
    t.eq({ name = "lab" }, t.host.hosts.drain()[1])
    local items = remote.complete_disconnect("st")
    t.eq({ "studio", 1 }, { items[1].label, #items })
  end)
end)

t.it("asks the computer of an epic and of a project for their state", function()
  client()
  local epic = require("naive.epic")
  local requests = require("naive.epic.requests")
  t.host.hosts.changed("studio", "Studio")
  local coordinator = { id = 2, uuid = "s2", host = "studio", links = { [epic.links.notes] = "e1" } }
  naive.task._invoke(requests.jump, requests.target(coordinator, epic.questions, "Ship it?"))
  t.eq(nil, request("epic.notes"))
  t.eq("e1", request("epic.notes", "studio").payload)

  naive.sessions.list = function()
    return { { id = 2, root = "/work", active = true, host = "studio" } }
  end
  local run
  naive.commands.add = function(_, command)
    run = command
  end
  require("naive.worktrees.client").setup()
  naive.task._invoke(run)
  t.eq(nil, request("worktrees.list"))
  t.eq({ root = "/work", sizes = false }, request("worktrees.list", "studio").payload)
end)

t.it("follows an epic request to its own computer when a copy has the same sessions", function()
  local receive = client()
  local epic = require("naive.epic")
  local requests = require("naive.epic.requests")
  t.host.hosts.changed("studio", "Studio")
  local function copy(id, host)
    return {
      id = id,
      uuid = "same",
      host = host,
      status = "done",
      conversation = "chat:" .. id,
      links = { [epic.links.notes] = "e1" },
    }
  end
  local here, there = copy(1), copy(2, "studio")
  naive.sessions.list = function(filter)
    local found = {}
    for _, session in ipairs { here, there } do
      if not filter or (filter.uuid or session.uuid) == session.uuid and (filter.id or session.id) == session.id then
        found[#found + 1] = session
      end
    end
    return found
  end
  naive.windows.find = function() end
  naive.windows.open = function(conversation)
    here.opened = conversation
  end
  naive.sessions.turns = function()
    return {}
  end
  local replied
  local notes = { text = "## " .. epic.questions .. "\n\n- Ship it?\n" }
  for _, case in ipairs { { there, "studio" }, { here } } do
    local target = requests.target(case[1], epic.questions, "Ship it?")
    naive.task._invoke(requests.jump, target)
    receive({ type = "reply", id = request("epic.notes", case[2]).id, payload = notes }, case[2])
    t.eq(case[1].conversation, here.opened)
    naive.task._invoke(requests.reply, target, function(session)
      replied = session.id
    end)
    receive({ type = "reply", id = request("epic.notes", case[2]).id, payload = notes }, case[2])
    t.eq(case[1].id, replied)
  end
end)

t.it("keeps daemon toasts when the client clears idle and terminal announcements", function()
  local receive = client()
  package.loaded["naive.notifications"] = nil
  require("naive.notifications")
  local shown = {}
  local notices <close> = t.stub(naive, {
    notify = function(text)
      shown[#shown + 1] = text
      return { close = function() end }
    end,
  })
  naive.scope("sounds", { clear = true }):close()
  local function announce()
    local idle = { announce = true, session = { id = 1, active = true } }
    naive.sessions.events.idle:emit(idle)
    t.host.route("terminal.notification", { terminal = { focused = false }, title = "Shell", body = "Done" })
    flush()
  end
  announce()
  t.eq({ "Agent finished", "Shell · Done" }, shown)
  naive.scope("notifications", { clear = true }):close()
  announce()
  t.eq({ "Agent finished", "Shell · Done" }, shown)
  receive({ type = "event", topic = "naive.notify", payload = { id = 1, content = "Daemon error" } })
  t.eq({ "Agent finished", "Shell · Done", "Daemon error" }, shown)
  local progress = { key = 2, value = { content = "Syncing", opts = { duration = 0 } } }
  receive({ type = "event", topic = "naive.notify.active", payload = progress })
  t.eq("Syncing", shown[4])
end)
