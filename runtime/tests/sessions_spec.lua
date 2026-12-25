local t = require("test")

t.describe("Session navigation", function()
  t.it("keeps the only session focused", function(app)
    app:open("/a")
    app:feed("]s")
    t.eq("/a", app:current().cwd)
    app:feed("[s")
    t.eq("/a", app:current().cwd)
  end)

  t.it("follows sidebar activity and nesting in both directions", function(app)
    app:restore { { updated_at = 10 }, {}, { parent = 1 }, {} }
    t.eq({ 1, 3, 4, 2 }, app:list_ids("sessions"))
    t.eq(4, app:current().id)

    for _, step in ipairs { { "[s", 3 }, { "[s", 1 }, { "[s", 2 }, { "]s", 1 }, { "]s", 3 } } do
      app:feed(step[1])
      t.eq(step[2], app:current().id)
    end
  end)

  t.it("leaves an active settled session and skips it on wraparound", function(app)
    app:restore { {}, {}, { stage = "settled" } }
    t.eq({ 2, 1, 0, 3 }, app:list_ids("sessions"))
    app:feed("[s")
    t.eq(1, app:current().id)
    app:feed("]s")
    t.eq(2, app:current().id)
  end)
end)

t.describe("Subagents in the sidebar", function()
  local organize = require("naive.sessions")
  local delegated = { ["naive:subagent"] = "spawn", ["naive:report"] = "sent" }
  local spawned = { ["naive:subagent"] = "spawn" }

  local function lists(sessions)
    local result = {}
    for i, session in ipairs(sessions) do
      session.id, session.updated_at, session.links = i, -i, session.links or {}
      session.status = session.status or "done"
    end
    for i, list in ipairs({ organize.split(sessions) }) do
      result[i] = {}
      for _, session in ipairs(list) do table.insert(result[i], session.id) end
    end
    return result
  end

  t.it("leave when they are done and stay while they need attention", function()
    t.eq({ { 1, 3 }, {}, { 2 } }, lists { {}, { parent = 1, links = delegated }, { parent = 1 } })
    for _, state in ipairs({ { status = "working" }, { status = "needs_input" }, { active = true },
      { has_draft = true }, { queued = true }, { background = 1 } }) do
      state.parent, state.links = 1, delegated
      t.eq({ { 1, 2 }, {}, {} }, lists { {}, state })
    end
    -- Without a parent there is nowhere else to find it.
    t.eq({ { 1 }, {}, {} }, lists { { links = delegated } })
  end)

  t.it("keep a task of the user until its result is read", function()
    t.eq({ { 1, 2 }, {}, {} }, lists { {}, { parent = 1, links = spawned, unread = true } })
    t.eq({ { 1 }, {}, { 2 } }, lists { {}, { parent = 1, links = spawned } })
    t.eq({ { 1 }, {}, { 2 } }, lists { {}, { parent = 1, links = delegated, unread = true } })
  end)

  t.it("stay while a task below them is running", function()
    t.eq({ { 1, 2, 3 }, {}, {} }, lists { {}, { parent = 1, links = delegated },
      { parent = 2, links = delegated, status = "working" } })
  end)

  t.it("follow a rule that a plugin can replace", function()
    organize.listed = function() return true end
    t.eq({ { 1, 2 }, {}, {} }, lists { {}, { parent = 1, links = delegated } })
  end)
end)

local function projects(count)
  local sessions = {}
  for i = 1, count do sessions[i] = { title = "task " .. i } end
  return sessions
end

t.it("tells in the sidebar how long ago a session was last used", function(app)
  local now = os.time()
  app:restore({
    { title = "today", updated_at = (now - 59 * 60) * 1000000 },
    { title = "hours", updated_at = (now - 5 * 3600) * 1000000 },
    { title = "days", updated_at = (now - 3 * 86400) * 1000000 },
    { title = "unknown" },
  })
  local details
  naive.ui.root(function(ctx)
    local list = require("naive.components.sidebar")(ctx)
    details = {}
    for _, session in ipairs(list.items) do details[session.title] = list.render(session, {})[2][1].text end
    return list
  end)
  app:panes(80, 24)
  for title, age in pairs({ today = false, hours = "5h", days = "3d", unknown = false }) do
    t.eq(age, details[title]:match(" · (%d+%a)$") or false)
    assert(not details[title]:find(" · $"), details[title])
  end
end)

t.describe("Session picker", function()
  t.it("requires an open session", function(app)
    app:feed(" s")
    t.eq("No sessions yet", app:notice())
  end)

  t.it("follows sidebar order and includes folded sessions", function(app)
    local sessions = projects(5)
    sessions[1].updated_at = 10
    sessions[2].stage = "settled"
    sessions[3].parent = 1
    sessions[4].stage = "settled"
    app:restore(sessions)
    t.eq({ 1, 3, 5, 0 }, app:list_ids("sessions"))
    app:feed(" s")
    local rows = app:dialog(120, 40).rows
    for i, id in ipairs { 1, 3, 5, 4, 2 } do
      t.eq("task " .. id, rows[2 * i - 1]:match("task %d+$"))
    end
  end)

  t.it("lets a plugin override the default order", function(app)
    require("naive.pickers").session_order = function(a, b) return a.id < b.id end
    app:restore(projects(2))
    app:feed(" s")
    app:feed("<CR>")
    t.eq(1, app:current().id)
  end)

  t.it("keeps its size while filtering and moves the preview on resize", function(app)
    app:restore(projects(2))
    app:feed(" s")
    local wide = app:dialog(180, 48)
    t.eq({ 112, 24 }, { wide.width, wide.height })
    assert(wide.preview_x > wide.x + 40)
    app:filter("project-2")
    local filtered = app:dialog(180, 48)
    t.eq(wide.width, filtered.width)
    t.eq(wide.height, filtered.height)
    t.eq(wide.x, filtered.x)
    t.eq(wide.y, filtered.y)
    local narrow = app:dialog(80, 24)
    assert(narrow.preview_y > narrow.y + 4)
    local small = app:dialog(48, 14)
    t.eq(nil, small.preview)
    t.eq(2, #small.rows)
    t.eq({ "project-2" }, small.highlights[2])
  end)

  for row = 1, 2 do
    t.it("opens the scrolled session from line " .. row, function(app)
      app:restore(projects(20))
      app:feed(" s")
      local page = #app:dialog().rows // 2
      for _ = 1, page - 1 + 5 do app:feed("<Down>") end
      local rows = app:dialog().rows
      assert(rows[1]:match("task 15$") and rows[2]:find("project-15", 1, true))
      app:click(row)
      t.eq(15, app:current().id)
    end)
  end
end)

t.it("settles the session under the cursor without moving focus", function(app)
  app:restore(projects(4))
  app:feed("]s")
  app:feed("]s")
  app:select("sessions", 4)
  for _, step in ipairs { { 4, { 3, 2, 1, 0 } }, { 3, { 2, 1, 0 } } } do
    app:feed(" d")
    t.eq("Settled · task " .. step[1], app:notice())
    t.eq(step[2], app:list_ids("sessions"))
    t.eq(2, app:current().id)
    t.eq("sessions", app:focused())
  end
  app:select("sessions", 0)
  app:feed(" D")
  t.eq(nil, app:dialog())
  t.eq("Move to a session first", app:notice())
end)

t.describe("Agent handoff", function()
  t.it("keeps the goal and recent work within the byte limit without splitting Unicode", function()
    local recent = { { prompt = "Fix parser", items = {
      { kind = "thinking", text = "private" },
      { kind = "command", text = "output" },
      { kind = "prompt", status = "failed", text = "unsent" },
      { kind = "message", text = ("🍊"):rep(15000) .. "Ready" },
    } } }
    local text, clipped = require("naive.conversation").excerpt(recent, 48000)
    assert(clipped and utf8.len(text) and #text <= 48000)
    assert(text:find("Fix parser") and text:find("Ready$"))
    assert(not text:find("private") and not text:find("output") and not text:find("unsent"))
  end)
end)
