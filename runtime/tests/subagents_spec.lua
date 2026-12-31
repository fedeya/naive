local t = require("test")
local agents = require("naive.subagents")

t.it("goes up one level from a nested conversation", function(app)
  app:restore { { title = "Root" }, { parent = 1 }, { parent = 2 } }
  app:feed("gu")
  t.eq(2, app:current().id)
  app:feed("gu")
  t.eq(1, app:current().id)
  app:feed("gas")
  t.eq("No subagents in this conversation", app:notice())
end)

t.it("groups updates by native thread and keeps running agents first", function()
  local turns, sessions = naive.sessions.turns, naive.sessions.list
  local function agent(id, status, title)
    return { id = id, status = status, data = {
      agent = { provider = "codex", id = id, title = title, spawn = title ~= nil },
    } }
  end
  naive.sessions.turns = function()
    return {
      { items = { agent("a", "running", "Read"), agent("b", "running", "Review") } },
      { items = { agent("a", "completed"), agent("unrelated", "running") } },
    }
  end
  naive.sessions.list = function() return {} end
  local items = agents.list(1)
  naive.sessions.turns, naive.sessions.list = turns, sessions
  t.eq(2, #items)
  t.eq("Review", items[1].title)
  t.eq("Read", items[2].title)
  t.eq("completed", items[2].status)
end)

t.it("keeps the subagent picker compact and scrolls to later tasks", function(app)
  app:restore { { title = "Root" } }
  local list = agents.list
  agents.list = function()
    local items = {}
    for i = 1, 12 do
      items[i] = { id = tostring(i), title = "Task " .. i, status = "running" }
    end
    return items
  end
  app:feed("gas")
  agents.list = list
  local wide = app:dialog(200, 60)
  t.eq({ 70, 19, 12 }, { wide.width, wide.height, #wide.rows })
  app:filter("", "n")
  app:feed("G")
  local last = app:dialog(200, 60)
  assert(last.rows[last.selected]:find("Task 12"))
  app:filter("Task 12")
  local filtered = app:dialog(200, 60)
  t.eq({ 70, 19, 1 }, { filtered.width, filtered.height, #filtered.rows })
  local narrow = app:dialog(48, 10)
  assert(narrow.width < 48 and narrow.height < 10)
end)

t.it("lists a session that an agent started once, with its current title", function()
  local turns, sessions = naive.sessions.turns, naive.sessions.list
  local function row(uuid, spawn)
    return { id = uuid, status = "completed", data = { agent = { session = uuid, title = "Task", spawn = spawn } } }
  end
  naive.sessions.turns = function()
    return { { items = { row("child", true), row("independent", true), row("deleted", true), row("messaged", false) } } }
  end
  naive.sessions.list = function()
    return {
      { id = 1, uuid = "lead", links = {} },
      { id = 2, uuid = "child", parent = 1, title = "Renamed", status = "working", links = { ["naive:subagent"] = "spawn" } },
      { id = 3, uuid = "independent", title = "Independent", status = "done", links = {} },
      { id = 4, uuid = "messaged", title = "Messaged", status = "done", links = {} },
    }
  end
  local items = agents.list(1)
  naive.sessions.turns, naive.sessions.list = turns, sessions
  t.eq({ "Renamed", "Independent" }, { items[1].title, items[2].title })
  t.eq({ 2, 3, "working" }, { items[1].session, items[2].session, items[1].status })
  t.eq(2, #items)
end)

t.it("refreshes subagents on session events and releases the picker on close", function(app)
  app:restore { { title = "Root" } }
  local parent = app:current().id
  local calls = 0
  local list <close> = t.stub(agents, {
    list = function()
      calls = calls + 1
      return { { key = "task", title = "Task " .. calls, status = "running" } }
    end,
  })
  app:feed("gas")
  local function update()
    naive.sessions.events.synced:emit({ session = app:current() })
    for _ = 1, 12 do app:timers() end
  end
  update()
  assert(app:dialog().rows[1]:find("Task 2"))
  app:close()
  update()
  t.eq(2, calls)
  t.eq(parent, app:current().id)
end)

t.it("coalesces transcript revisions and drops refreshes queued before close", function(app)
  app:restore { { title = "Root" } }
  local revision, loads = 1, 0
  local sessions <close> = t.stub(naive.sessions, {
    revision = function() return revision end,
  })
  local list <close> = t.stub(agents, {
    list = function()
      loads = loads + 1
      return { { key = "task", title = "Task " .. revision, status = "running" } }
    end,
  })
  app:feed("gas")
  app:dialog()
  revision = 2
  app:dialog()
  revision = 3
  app:dialog()
  for _ = 1, 12 do app:timers() end
  assert(app:dialog().rows[1]:find("Task 3"))
  t.eq(2, loads)
  revision = 4
  app:dialog()
  app:close()
  for _ = 1, 12 do app:timers() end
  t.eq(2, loads)
end)
