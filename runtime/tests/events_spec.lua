local t = require("test")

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
    naive.on("review.ready", function(event) table.insert(calls, event.branch) end)
    naive.on("review.ready", function() table.insert(calls, "second") end)
    naive.emit("review.ready", { branch = "feature" })
    naive.on("review.ready", function() error("too late") end)
    t.eq({}, calls)
    drain()
    t.eq({ "feature", "second" }, calls)
  end)

  t.it("removes only one registration, including pending calls", function()
    local calls = 0
    local function record() calls = calls + 1 end
    local stop = naive.on("review.ready", record)
    local other = naive.on("review.ready", record)
    naive.emit("review.ready")
    stop()
    stop()
    drain()
    t.eq(1, calls)
    other()
    naive.emit("review.ready")
    t.eq(0, #queue)
  end)

  t.it("clears a named group across events and replaces queued listeners", function()
    local group = naive.group("review")
    local calls = {}
    group:on("review.ready", function() error("old") end)
    group:on("review.open", function() error("old") end, { once = true })
    naive.on("review.open", function() table.insert(calls, "independent") end)
    naive.emit("review.open")
    local replacement = naive.group("review", { clear = true })
    replacement:on("review.ready", function() table.insert(calls, "new") end)
    naive.emit("review.ready")
    drain()
    group:clear()
    naive.emit("review.ready")
    drain()
    t.eq({ "independent", "new" }, calls)
  end)

  t.it("clears a group with a role only on its side", function()
    local calls = {}
    local function listen(role, clear)
      naive.group("review", { role = role, clear = clear }):on("review.ready", function()
        table.insert(calls, role or "both")
      end)
    end
    local function heard()
      calls = {}
      naive.dispatch("review.ready")
      return calls
    end
    listen("daemon")
    listen()
    listen("client", true)
    listen("client", true)
    t.eq({ "daemon", "both", "client" }, heard())
    listen("daemon", true)
    t.eq({ "both", "client", "daemon" }, heard())
    naive.group("review", { clear = true })
    t.eq({}, heard())
  end)

  t.it("reserves a one-shot listener for the first emission even during recursion", function()
    local calls = {}
    naive.on("review.ready", function(event)
      table.insert(calls, event.branch)
      naive.emit("review.ready", { branch = "nested" })
    end, { once = true })
    naive.emit("review.ready", { branch = "first" })
    naive.emit("review.ready", { branch = "second" })
    t.eq(1, #queue)
    drain()
    t.eq({ "first" }, calls)
  end)

  t.it("lists grouped and independent listeners in the command picker", function(app)
    naive.on("review.ready", function() end, { once = true, desc = "Show review" })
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
    naive.group("github"):clear()
    naive.group("delegation"):clear()
    naive.group("lineage"):clear()
    naive.group("schedules"):clear()
    naive.group("notifications"):clear()
    local commands = {}
    naive.system = function(command, _, done)
      table.insert(commands, command)
      done()
    end
    sounds.request = { "player", "/my sounds/input.wav" }
    sounds.completed = false
    naive.emit("session.request", { session = { id = 1 }, request_id = "approve" })
    naive.emit("session.finish", { session = { id = 1 }, outcome = "completed" })
    drain()
    t.eq({ { "player", "/my sounds/input.wav" } }, commands)

    sounds.request = false
    sounds.completed = { "player", "done.wav" }
    naive.emit("session.request", { session = { id = 2 }, request_id = "approve" })
    for _, outcome in ipairs({ "interrupted", "failed", "completed" }) do
      naive.emit("session.finish", { session = { id = 2 }, outcome = outcome })
    end
    drain()
    t.eq(2, #commands)
    t.eq({ "player", "done.wav" }, commands[2])
    naive.group("sounds"):clear()
    naive.group("idle"):clear()
    naive.group("moves"):clear()
    naive.group("recap"):clear()
    naive.group("session_state"):clear()
    naive.emit("session.finish", { session = { id = 2 }, outcome = "completed" })
    t.eq(0, #queue)
  end)
end)

t.describe("Ordered dispatch", function()
  t.it("shares changes, respects removals and stops on cancellation", function()
    local stop
    naive.on("edit", function(event)
      stop()
      naive.on("edit", function() error("too late") end)
      event.text = "changed"
    end)
    stop = naive.on("edit", function() error("removed") end)
    naive.on("edit", function(event)
      event.text = event.text .. " again"
      event.cancelled = true
    end)
    naive.on("edit", function() error("cancelled") end)
    local event = naive.dispatch("edit", {})
    t.eq({ text = "changed again", cancelled = true }, event)
    t.eq(0, #queue)
  end)

  t.it("reserves once across nested dispatch and queued notifications", function()
    local calls = {}
    naive.on("action", function()
      calls[#calls + 1] = "first"
      naive.dispatch("action")
    end, { once = true })
    naive.dispatch("action")
    naive.on("action", function(event) calls[#calls + 1] = event.name end, { once = true })
    naive.emit("action", { name = "queued" })
    naive.dispatch("action", { name = "late" })
    drain()
    t.eq({ "first", "queued" }, calls)
  end)
end)

t.it("lists scope names and preserves replacements created during clear", function(app)
  local scope = naive.scope("named-policy")
  scope:on("demo.entry", function() end)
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
    replacement:on("demo.entry", function() calls = calls + 1 end)
  end)
  naive.group("named-policy"):clear()
  naive.dispatch("demo.entry")
  assert(replacement and not replacement.closed)
  t.eq(1, calls)
end)
