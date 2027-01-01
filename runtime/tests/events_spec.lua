local t = require("test")
naive.defaults.setup()

local ready = naive.stream.new({ name = "review.ready", deferred = true })
local opened = naive.stream.new({ deferred = true })
local edit = naive.hook.new()
local action = naive.hook.new()
local demo = naive.hook.new({ name = "demo.entry" })
local queue = {}
naive.defer = function(ms, callback)
  t.eq(0, ms)
  table.insert(queue, callback)
end
local function drain()
  while #queue > 0 do table.remove(queue, 1)() end
end

t.describe("Event listeners", function()
  t.it("delivers named fields in order and ignores late registrations", function()
    local calls = {}
    ready:on(function(event) table.insert(calls, event.branch) end)
    ready:on(function() table.insert(calls, "second") end)
    ready:emit({ branch = "feature" })
    ready:on(function() error("too late") end)
    t.eq({}, calls)
    drain()
    t.eq({ "feature", "second" }, calls)
  end)

  t.it("removes only one registration, including pending calls", function()
    local calls = 0
    local function record() calls = calls + 1 end
    local stop = ready:on(record)
    local other = ready:on(record)
    ready:emit({})
    stop()
    stop()
    drain()
    t.eq(1, calls)
    other()
    ready:emit({})
    t.eq(0, #queue)
  end)

  t.it("clears a named group across events and replaces queued listeners", function()
    local group = naive.scope("review")
    local calls = {}
    group:on(ready, function() error("old") end)
    group:on(opened, function() error("old") end, { once = true })
    opened:on(function() table.insert(calls, "independent") end)
    opened:emit({})
    local replacement = naive.scope("review", { clear = true })
    replacement:on(ready, function() table.insert(calls, "new") end)
    ready:emit({})
    drain()
    replacement:clear()
    ready:emit({})
    drain()
    t.eq({ "independent", "new" }, calls)
  end)

  t.it("clears a scope with a role only on its side", function()
    local policy = naive.hook.new()
    local calls = {}
    local function listen(role, clear)
      naive.scope("review", { role = role, clear = clear }):hook(policy, function()
        table.insert(calls, role or "both")
      end)
    end
    local function heard()
      calls = {}
      policy:run({})
      return calls
    end
    listen("daemon")
    listen()
    listen("client", true)
    listen("client", true)
    t.eq({ "daemon", "both", "client" }, heard())
    listen("daemon", true)
    t.eq({ "both", "client", "daemon" }, heard())
    naive.scope("review", { clear = true })
    t.eq({}, heard())
  end)

  t.it("reserves a one-shot listener for the first emission even during recursion", function()
    local calls = {}
    ready:on(function(event)
      table.insert(calls, event.branch)
      ready:emit({ branch = "nested" })
    end, { once = true })
    ready:emit({ branch = "first" })
    ready:emit({ branch = "second" })
    t.eq(1, #queue)
    drain()
    t.eq({ "first" }, calls)
  end)

  t.it("lists grouped and independent listeners in the command picker", function(app)
    ready:on(function() end, { once = true, desc = "Show review" })
    app:feed(":")
    app:filter("events")
    app:feed("<CR>")
    for _, label in ipairs({ "sounds", "github", "auto_settle" }) do
      app:filter(label)
      local rows = table.concat(app:dialog(120, 32).rows, "\n")
      assert(rows:find(label, 1, true), rows)
    end
    app:filter("review.ready")
    local rows = table.concat(app:dialog(120, 32).rows, "\n")
    for _, label in ipairs({ "review.ready", "once", "Show review" }) do
      assert(rows:find(label, 1, true), rows)
    end
  end)

  t.it("reads sound commands and honors individual mutes and group removal", function()
    naive.sessions.list = function() return {} end
    local sounds = require("naive.sounds")
    naive.scope("github", { clear = true }):close()
    naive.scope("delegation", { clear = true }):close()
    naive.scope("lineage", { clear = true }):close()
    naive.scope("schedules", { clear = true }):close()
    naive.scope("waits.session", { clear = true }):close()
    naive.scope("notifications", { clear = true }):close()
    local commands = {}
    naive.system = function(command, _, done)
      table.insert(commands, command)
      done()
    end
    sounds.request = { "player", "/my sounds/input.wav" }
    sounds.completed = false
    t.host.route("session.request", { session = { id = 1 }, request_id = "approve" })
    t.host.route("session.finish", { session = { id = 1 }, outcome = "completed" })
    drain()
    t.eq({ { "player", "/my sounds/input.wav" } }, commands)

    sounds.request = false
    sounds.completed = { "player", "done.wav" }
    t.host.route("session.request", { session = { id = 2 }, request_id = "approve" })
    for _, outcome in ipairs({ "interrupted", "failed", "completed" }) do
      t.host.route("session.finish", { session = { id = 2 }, outcome = outcome })
    end
    drain()
    t.eq(2, #commands)
    t.eq({ "player", "done.wav" }, commands[2])
    naive.scope("sounds", { clear = true }):close()
    naive.scope("idle", { clear = true }):close()
    naive.scope("moves", { clear = true }):close()
    naive.scope("moves.claude", { clear = true }):close()
    naive.scope("recap", { clear = true }):close()
    naive.scope("session_state", { clear = true }):close()
    t.host.route("session.finish", { session = { id = 2 }, outcome = "completed" })
    t.eq(0, #queue)
  end)
end)

t.describe("Ordered hooks", function()
  t.it("shares changes, respects removals and stops on cancellation", function()
    local stop
    edit:add(function(event)
      stop()
      edit:add(function() error("too late") end)
      event.text = "changed"
    end)
    stop = edit:add(function() error("removed") end)
    edit:add(function(event)
      event.text = event.text .. " again"
      event.cancelled = true
    end)
    edit:add(function() error("cancelled") end)
    local event = edit:run({})
    t.eq({ text = "changed again", cancelled = true }, event)
    t.eq(0, #queue)
  end)

  t.it("reserves once across nested calls and removes the last handler", function()
    local calls = {}
    action:add(function()
      calls[#calls + 1] = "first"
      action:run({})
    end, { once = true })
    action:run({})
    action:add(function(event) calls[#calls + 1] = event.name end, { once = true })
    action:run({ name = "queued" })
    assert(not action:has())
    action:run({ name = "late" })
    drain()
    t.eq({ "first", "queued" }, calls)
  end)
end)

t.it("lists scope names and preserves replacements created during clear", function(app)
  local scope = naive.scope("named-policy")
  scope:on(demo, function() end)
  app:feed(":")
  app:filter("events")
  app:feed("<CR>")
  app:filter("demo.entry")
  local rows = table.concat(app:dialog(120, 32).rows, "\n")
  assert(rows:find("named-policy", 1, true), rows)
  local calls = 0
  ---@type Naive.Lifetime?
  local replacement
  scope:defer(function()
    replacement = naive.scope("named-policy")
    replacement:on(demo, function() calls = calls + 1 end)
  end)
  naive.scope("named-policy", { clear = true }):close()
  demo:run({})
  assert(replacement and not replacement.closed)
  t.eq(1, calls)
end)

t.it("keeps readiness available to late scopes without replaying impulses", function()
  local scope = naive.scope()
  local calls = {}
  local sessions <close> = t.stub(naive.sessions, { list = t.session_list({}) })
  naive.scope("backfill", { clear = true }):close()
  t.host.route("workspace.start")
  t.host.route("storage.ready")
  naive.workspace.daemon_ready:set(true)
  local pulse = naive.stream.new({ deferred = true })
  pulse:emit("missed")
  drain()
  scope:on(pulse, function() error("unexpected replay") end)
  local function observe(value)
    calls[#calls + 1] = value
  end
  scope:watch(naive.workspace.started, observe, { immediate = true })
  scope:watch(naive.workspace.storage_ready, observe, { immediate = true })
  scope:watch(naive.workspace.daemon_ready, observe, { immediate = true })
  t.host.route("workspace.start")
  drain()
  t.eq({ true, true, true }, calls)
  scope:close()
end)

t.it("allows a one-shot formatter during render but rejects new handlers", function(app)
  local hook = require("naive.conversation").agent_label
  local session = { provider = "codex", conversation_provider = "claude" }
  local labels = {}
  hook:add(function(event) event.label = "New" end, { once = true })
  naive.ui.root(function()
    local ok, err = pcall(hook.add, hook, print)
    assert(not ok and tostring(err):find("during render"))
    labels[1], labels[2] = hook(session), hook(session)
    return naive.ui.text(labels[1])
  end)
  app:open("/demo")
  app:panes(96, 24)
  t.eq({ "New", "Codex" }, labels)
  assert(not hook:has())
end)

t.it("lists a derived stream once under its source name and owning scope", function()
  local source = naive.stream.new({ name = "demo.alert" })
  local scope = naive.scope("alerts")
  local rows
  local picker <close> = t.stub(naive.ui, {
    select = function(entries, opts)
      rows = {}
      for _, entry in ipairs(entries) do
        local name, detail = opts.format_item(entry)
        if name == "demo.alert" or detail:find("Show alert", 1, true) then
          rows[#rows + 1] = name .. " " .. detail
        end
      end
    end,
  })
  local filtered = source:filter(function(value) return value end)
  scope:on(filtered:debounce(10), function() end, { desc = "Show alert" })
  require("naive.events").show()
  t.eq({ "demo.alert alerts · Show alert" }, rows)
  scope:close()
  require("naive.events").show()
  t.eq({}, rows)
end)
