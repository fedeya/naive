local t = require("test")

local function session(id, more)
  local value = {
    id = id, uuid = "uuid-" .. id, title = "Task " .. id, root = "/orchard", project = "orchard", cwd = "/orchard",
    provider = "codex", backend = "codex", agent = "codex", links = {}, status = "done", updated_at = id * 1000000,
    saved = true, finished = true, busy = false, unread = false, steerable = false, stage = "active",
  }
  for key, field in pairs(more or {}) do value[key] = field end
  return value
end

---Run the plugin against a fake `naive web` process.
local function fixture(sessions, turns)
  local queue, sent, calls, revision = {}, {}, {}, 1
  naive.defer = function(ms, fn) queue[#queue + 1] = { ms = ms, fn = fn } end
  naive.notify = function(text) calls[#calls + 1] = { "notify", text } end
  naive.sessions.list = function(opts)
    local rows = {}
    for _, item in ipairs(sessions) do
      if not (opts and opts.writable and item.foreign) then rows[#rows + 1] = item end
    end
    return rows
  end
  naive.sessions.turns = function() return turns end
  naive.sessions.revision = function() return revision end
  for _, name in ipairs { "follow_up", "steer", "interrupt" } do
    naive.sessions[name] = function(...) calls[#calls + 1] = { name, ... } return true end
  end
  naive.requests.respond = function(item, ...) calls[#calls + 1] = { "respond", item.id, ... } end
  local options, exit
  naive.executable = "/bin/naive"
  naive.system = function(argv, opts, on_exit)
    calls[#calls + 1] = { "system", table.concat(argv, " ") }
    options, exit = opts, on_exit
    return {
      write = function(_, text) sent[#sent + 1] = naive.json.decode(text) end,
      kill = function() calls[#calls + 1] = { "kill" } end,
    }
  end
  local web = require("naive.web")
  queue = {}
  -- Timers run when the spec asks; immediate callbacks run at once.
  local function settle(timers)
    local ran = queue
    queue = {}
    for _, entry in ipairs(ran) do
      if entry.ms == 0 or timers then entry.fn() else queue[#queue + 1] = entry end
    end
  end
  local api = { web = web, calls = calls, sent = sent }
  function api.say(event)
    options.on_stdout { naive.json.encode(event) }
    settle() settle() settle()
  end
  function api.tick() revision = revision + 1 settle(true) end
  function api.exit(result) exit(result) end
  function api.act(event)
    event.type, event.request, event.device = "action", 7, "phone"
    api.say(event)
    return sent[#sent].error
  end
  web.start()
  function api.options() return options end
  return api
end

local function turn(requests)
  return { index = 1, prompt = "Fix it", status = "done", accepted = true, requests = requests, items = {
    { id = "a", kind = "command", status = "completed", title = "Shell   rg\nharvest" },
    { id = "b", kind = "edit", status = "failed", title = "Edit   src/harvest.rs" },
    { id = "c", kind = "message", status = "completed", text = "Done" },
    { id = "d", kind = "thinking", status = "completed", title = "Thought", text = "private" },
    { id = "e", kind = "command", status = "running", title = "Shell   cargo test" },
  } }
end

t.it("folds activity between messages behind its latest step", function()
  local web = require("naive.web")
  t.eq({
    { kind = "fold", id = "a", count = "failed", tone = "error", busy = false, lines = {
      { name = "Shell", text = "rg harvest", tone = "" }, { name = "Edit", text = "src/harvest.rs", tone = "error" } } },
    { kind = "message", id = "c", text = "Done" },
    { kind = "fold", id = "e", count = "", tone = "", busy = true, lines = {
      { name = "Shell", text = "cargo test", tone = "" } } },
  }, web.blocks(turn()))
end)

t.it("takes every color from the current colorscheme", function()
  local web = require("naive.web")
  naive.colorscheme("rose-pine-main")
  local dark = web.theme()
  t.eq({ false, "#191724", "#ebbcba" }, { dark.light, dark.colors.base, dark.colors.accent })
  for name in pairs(web.colors) do assert(dark.colors[name]:match("^#%x%x%x%x%x%x$"), name) end
  naive.colorscheme("paper")
  assert(web.theme().light)
end)

t.it("shows what a waiting session asks in the list", function()
  naive.sessions.turns = function()
    return { { requests = { { title = "Run a command", description = "cargo\ntest" } } } }
  end
  local web = require("naive.web")
  t.eq("cargo test", web.entry(session(1, { status = "needs_input", busy = true })).note)
  t.eq(nil, web.entry(session(1)).note)
  t.eq({ text = "●", tone = "info", busy = true }, web.mark(session(1, { status = "working", busy = true, finished = false })))
end)

t.it("puts sessions that need the user first and leaves out settled ones", function()
  local web = require("naive.web")
  local groups = web.groups {
    session(1), session(2, { status = "working", busy = true }), session(3, { status = "needs_input", busy = true }),
    session(4, { stage = "settled" }), session(5),
  }
  local ids = {}
  for i, group in ipairs(groups) do
    ids[i] = {}
    for j, item in ipairs(group.sessions) do ids[i][j] = item.id end
  end
  t.eq({ { 3 }, { 2 }, { 5, 1 } }, ids)
end)

t.it("starts from init.lua once the workspace runs", function()
  local deferred
  naive.defer = function(ms, fn) deferred = { ms, fn } end
  local web = require("naive.web")
  web.setup { port = 4300 }
  t.eq({ 0, web.start }, deferred)
  t.eq(4300, web.port)
  assert(not web.running())
end)

t.it("starts one service and sends only what somebody watches", function()
  local app = fixture({ session(1), session(2) }, { turn() })
  app.web.start()
  t.eq({ { "system", "/bin/naive web --port 4280" } }, app.calls)
  assert(app.options().service and app.options().stdin)
  app.tick()
  t.eq(0, #app.sent)
  app.say { type = "watch", list = false, sessions = { "uuid-1" } }
  t.eq({ "theme", "uuid-1" }, { app.sent[1].type, app.sent[2].id })
  app.tick()
  t.eq(2, #app.sent)
  app.say { type = "watch", list = true, sessions = { "gone" } }
  t.eq("This session no longer exists", app.sent[4].notice)
  t.eq("sessions", app.sent[5].type)
end)

t.it("sends, steers and refuses messages for the reason shown on the page", function()
  local busy = session(2, { busy = true, status = "working" })
  local app = fixture({ session(1), busy, session(3, { foreign = true }) }, { turn() })
  t.eq(nil, app.act { action = "send", session = "uuid-1", text = "Go on" })
  t.eq({ "follow_up", 1, "Go on" }, app.calls[#app.calls])
  assert(app.act({ action = "send", session = "uuid-1", text = " \n" }):find("Write a message"))
  assert(app.act({ action = "send", session = "uuid-2", text = "Wait" }):find("busy"))
  busy.steerable = true
  t.eq(nil, app.act { action = "send", session = "uuid-2", text = "Wait" })
  t.eq({ "steer", 2, "Wait" }, app.calls[#app.calls])
  t.eq(nil, app.act { action = "interrupt", session = "uuid-2" })
  t.eq({ "interrupt", 2 }, app.calls[#app.calls])
  local count = #app.calls
  assert(app.act({ action = "send", session = "uuid-3", text = "Hi" }):find("Another Naive window"))
  assert(app.act({ action = "interrupt", session = "uuid-3" }):find("Another Naive window"))
  assert(app.act({ action = "send", session = "missing", text = "Hi" }):find("no longer exists"))
  t.eq(count, #app.calls)
end)

t.it("accepts only the actions an open request offers, once", function()
  local item = { id = "r1", turn = 9, kind = "approval", title = "Run", description = "rm x", actions = {
    { id = "approve", label = "Approve" }, { id = "decline", label = "Decline" } } }
  local app = fixture({ session(1, { busy = true, status = "needs_input" }) }, { turn { item } })
  local count = #app.calls
  local press = function(button) return app.act { action = "press", session = "uuid-1", item = "9/r1", button = button } end
  assert(press("approve_everything"))
  t.eq(count, #app.calls)
  t.eq(nil, press("approve"))
  t.eq({ "respond", "r1", "approve" }, app.calls[#app.calls])
  item.responding = true
  assert(press("decline"):find("already answered"))
end)

t.it("answers every question of a request together", function()
  local item = { id = "q", turn = 9, kind = "question", title = "Format?", actions = {
    { id = "submit", label = "Submit" }, { id = "decline", label = "Cancel" } }, data = { questions = {
    { title = "Format?", options = { { label = "CSV" }, { label = "PDF" } }, write = true },
    { title = "Who?", options = {}, write = true } } } }
  local app = fixture({ session(1, { busy = true, status = "needs_input" }) }, { turn { item } })
  local answer = function(...) return app.act { action = "answer", session = "uuid-1", item = "9/q", answers = { ... } } end
  assert(answer({ choice = 2, text = "" }, { text = "" }))
  assert(answer({ choice = 3, text = "" }, { text = "Ana" }))
  t.eq(nil, answer({ choice = 2, text = "" }, { text = "Ana" }))
  t.eq({ "respond", "q", "submit", naive.json.encode { 2, "Ana" } }, app.calls[#app.calls])
end)

t.it("reports why the pages stopped and can start again", function()
  local app = fixture({}, {})
  app.options().on_stderr { "Address already in use" }
  app.exit { code = 1 }
  assert(not app.web.running())
  t.eq({ "notify", "Web stopped · Address already in use" }, app.calls[#app.calls])
  app.web.start()
  assert(app.web.running())
end)
