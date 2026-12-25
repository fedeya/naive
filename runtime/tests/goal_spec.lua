local t = require("test")
local example = package.searchpath("test", package.path):gsub("runtime/tests/test%.lua$", "examples/goal.lua")
local goal = dofile(example)

local notes = "# Login\n\n## Plan\n\n- Port tokens\n- Swap middleware\n\n## Decisions\n\n## Open questions\n"

-- Keep the notes in memory. The disk is only reached through io and os.
local function files()
  local disk = {}
  goal.directory = "/goals"
  io.open = function(path, mode)
    if mode == "rb" and not disk[path] then return nil, "missing" end
    local file = {
      read = function() return disk[path] end,
      write = function(self, text) disk[path] = text return self end,
      close = function() return true end,
    }
    return setmetatable(file, { __close = function() end })
  end
  os.rename = function(from, to) disk[to], disk[from] = disk[from], nil return true end
  os.remove = function(path) disk[path] = nil return true end
  return disk
end

local function session(id, parent, status, links)
  return { id = id, uuid = "s" .. id, parent = parent, status = status, provider = "codex",
    title = "Task " .. id, links = links or { ["naive:subagent"] = "spawn" } }
end

t.it("edits one section and leaves the rest of the notes alone", function()
  local text = goal.edit(notes, "Decisions", "Opaque\n tokens")
  t.eq(notes:gsub("## Decisions\n", "## Decisions\n\n- Opaque tokens\n"), text)
  text = goal.edit(text, "Decisions", "Keep /v1")
  assert(text:find("- Opaque tokens\n- Keep /v1\n\n## Open questions\n", 1, true), text)
  text = goal.edit(notes, "Plan", "Port the tokens", "Port  tokens")
  assert(text:find("## Plan\n\n- Port the tokens\n- Swap middleware\n", 1, true), text)
  assert(not goal.edit(notes, "Plan", nil, "Swap middleware"):find("Swap"))
  -- An item of another section does not match.
  assert(not pcall(goal.edit, notes, "Decisions", nil, "Port tokens"))
end)

t.it("adds a section that the user removed", function()
  t.eq("# Login\n\n## Decisions\n\n- Keep /v1\n", goal.edit("# Login\n", "Decisions", "Keep /v1"))
end)

t.it("hides the title and empty sections", function()
  t.eq("## Plan\n\n- Port tokens\n- Swap middleware", goal.body(notes))
  t.eq("Why\n\n## Plan\n\n- A", goal.body("# Login\n\nWhy\n\n## Plan\n\n- A\n\n## Decisions\n"))
  t.eq("", goal.body("# Login\n\n## Plan\n"))
end)

t.it("finds the goal of nested tasks and leaves side chats out", function()
  local sessions = {
    session(1, nil, "done", { ["goal:notes"] = "a" }), session(2, 1, "done"), session(3, 1, "needs_input"),
    session(4, 2, "working"), session(5, 1, "done", {}), session(6, nil, "done", {}),
  }
  local coordinator, id = goal.find(sessions, 4)
  t.eq({ 1, "a" }, { coordinator.id, id })
  t.eq(nil, goal.find(sessions, 6))
  local found = {}
  for i, task in ipairs(goal.tasks(sessions, 1)) do found[i] = { task.session.id, task.depth, task.state } end
  t.eq({ { 2, 0, "done" }, { 4, 1, "working" }, { 3, 0, "waiting" } }, found)
end)

t.it("shares notes with tasks through tools and their first prompt", function()
  local disk = files()
  disk["/goals/a.md"] = notes
  local sessions = { session(1, nil, "working", { ["goal:notes"] = "a" }), session(2, 1, "new"), session(3, nil, "new", {}) }
  naive.sessions.list = function() return sessions end
  local function call(id, name, args) return naive.tools.call(sessions[id], nil, name, args) end
  call(2, "update_goal", { section = "Decisions", add = "Opaque tokens" })
  local result = call(1, "read_goal", {})
  assert(result.notes:find("- Opaque tokens", 1, true))
  t.eq("s2", result.tasks[1].session_id)
  for _, args in ipairs({ { section = "Plan" }, { section = "Other", add = "A" }, { section = "Plan", add = " " },
    { section = "Plan", add = "A", path = "/etc" } }) do
    assert(not pcall(call, 1, "update_goal", args), naive.json.encode(args))
  end
  assert(not pcall(call, 3, "read_goal", {}))

  local function context(id)
    local event = { session = sessions[id], text = "Work", context = "Earlier chat" }
    naive.dispatch("session.before_submit", event)
    return event.context
  end
  local text = context(2)
  assert(text:find("^Earlier chat\n\n") and text:find("> - Opaque tokens", 1, true), text)
  t.eq("Earlier chat", context(1))
  t.eq("Earlier chat", context(3))
  goal.context_bytes = 40
  disk["/goals/a.md"] = ("é"):rep(100)
  text = context(2)
  assert(utf8.len(text) and text:find("truncated", 1, true), text)
  -- A later prompt can rely on the conversation of the task.
  sessions[2].saved = true
  t.eq("Earlier chat", context(2))
end)

t.it("only instructs the coordinator", function()
  local function text(links)
    local coordinator = session(1, nil, "new", links)
    coordinator.cwd = "/work"
    local _, instructions = naive.tools.describe(coordinator)
    return instructions
  end
  assert(text({ ["goal:notes"] = "a" }):find(goal.coordinator, 1, true))
  assert(not text({}):find(goal.coordinator, 1, true))
end)

t.it("rejects URIs that leave the notes directory", function()
  assert(not pcall(goal.path, "../../secret"))
  assert(not pcall(naive.resources.get_or_create, { uri = "goal://../secret" }))
end)

t.it("explains how to start without a session", function(app)
  local disk = files()
  for command, notice in pairs({ goal = "Usage", ["goal Move login"] = "Open a session" }) do
    app:feed(":")
    app:filter(command)
    app:feed("<CR>")
    assert(app:notice():find(notice, 1, true), app:notice())
  end
  t.eq(nil, next(disk))
end)
