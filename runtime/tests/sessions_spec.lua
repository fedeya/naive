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
    t.one_project()
    app:restore { { updated_at = 10 }, {}, { parent = 1 }, {} }
    t.eq({ 1, 1, 3, 3, 4, 4, 2, 2 }, app:list_ids("sessions"))
    t.eq(4, app:current().id)

    for _, step in ipairs { { "[s", 3 }, { "[s", 1 }, { "[s", 2 }, { "]s", 1 }, { "]s", 3 } } do
      app:feed(step[1])
      t.eq(step[2], app:current().id)
    end
  end)

  t.it("leaves an active settled session and skips it on wraparound", function(app)
    t.one_project()
    app:restore { {}, {}, { stage = "settled" } }
    t.eq({ 2, 1 }, t.sessions(app))
    t.eq({ "section", 3, 3 }, app:list_ids("settled"))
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

  t.it("hide background work and results, including nested and manually spawned tasks", function()
    for _, state in ipairs({ { status = "working" }, { unread = true }, { has_draft = true },
      { queued = true }, { background = 1 } }) do
      state.parent, state.links = 2, spawned
      t.eq({ { 1 }, {}, { 2, 3 } }, lists { {}, { parent = 1, links = delegated }, state })
    end
    t.eq({ { 1, 2 }, {}, {} }, lists { { links = delegated }, { parent = 1 } })
  end)

  t.it("show the current task and requests that need a person", function()
    for _, state in ipairs({ { status = "needs_input" }, { active = true }, { send_failed = true } }) do
      state.parent, state.links = 1, delegated
      t.eq({ { 1, 2 }, {}, {} }, lists { {}, state })
    end
  end)

  t.it("follow a rule that a plugin can replace", function()
    organize.listed = function() return true end
    t.eq({ { 1, 2 }, {}, {} }, lists { {}, { parent = 1, links = delegated } })
  end)
end)

t.describe("Projects and sections in the sidebar", function()
  local organize = require("naive.sessions")
  local pr = "https://github.com/acme/app/pull/7"

  local function prepare(sessions)
    for i, session in ipairs(sessions) do
      session.id, session.updated_at, session.links = i, -i, session.links or {}
      session.status, session.root = session.status or "done", session.root or "/a"
      session.project, session.finished = session.root:match("[^/]+$"), session.status == "done"
    end
    return sessions
  end

  local function ids(sessions)
    local list = {}
    for i, session in ipairs(sessions) do list[i] = session.id end
    return list
  end

  local function shape(sessions)
    local outline = organize.outline(prepare(sessions))
    local projects = {}
    for i, project in ipairs(outline.projects) do
      projects[i] = { project.label, project.folded }
      for _, group in ipairs(project.groups) do
        table.insert(projects[i], { group.section.name, ids(group.sessions) })
      end
    end
    return projects, ids(outline.settled)
  end

  t.it("sort the open sessions of a project by what they need", function()
    require("naive.github")
    local projects, settled = shape {
      {}, { status = "working" }, { status = "needs_input" }, { unread = true },
      { links = { [pr] = "open" } }, { links = { [pr] = "merged" } }, { stage = "settled" },
      { status = "error", send_failed = true },
    }
    t.eq({ { "a", true,
      { "Needs you", { 3, 4, 8 } }, { "Working", { 2 } }, { "Idle", { 1, 5, 6 } },
    } }, projects)
    t.eq({ 7 }, settled)
  end)

  t.it("show automatic waits separately even when an intermediate reply is unread", function()
    local wait = { ["naive:schedule:1"] = '{"action":"prompt","wait":{"on":"session","key":"other"}}' }
    local timer = { ["naive:schedule:1"] = '{"action":"prompt","next":1234}' }
    local child = { ["naive:subagent"] = "spawn", ["naive:report"] = "pending" }
    local sessions = {
      { unread = true }, { parent = 1, links = child, root = "/b", status = "working" },
      { links = wait, unread = true }, { background = 1 }, { links = timer },
      { links = wait, status = "needs_input" }, { links = wait, send_failed = true },
    }
    t.eq({ { "a", true, { "Needs you", { 6, 7 } }, { "Waiting", { 1, 3, 4 } }, { "Idle", { 5 } } } },
      (shape(sessions)))
    t.eq({ 6, 7, 5, 1, 3, 4, 2 }, ids(organize.ordered(sessions)))
    child["naive:report"] = "sent"
    sessions[3].links, sessions[4].background = {}, 0
    t.eq({ { "a", true, { "Needs you", { 1, 3, 6, 7 } }, { "Idle", { 4, 5 } } } }, (shape(sessions)))
  end)

  t.it("keep a session with the tasks below it", function()
    local sessions = { {}, { parent = 1, status = "working" }, { parent = 2 }, {} }
    t.eq({ { "a", true, { "Working", { 1, 2, 3 } }, { "Idle", { 4 } } } }, (shape(sessions)))
    t.eq("Idle", sessions[1].section.name)
    t.eq("Working", sessions[2].section.name)
    sessions[3].status, sessions[3].finished = "needs_input", false
    t.eq({ { "a", true, { "Needs you", { 1, 2, 3 } }, { "Idle", { 4 } } } }, (shape(sessions)))
  end)

  t.it("inserts new descendants after their frozen siblings and before unrelated rows", function()
    local original = naive.ui.document_state
    naive.ui.document_state = function() return { focused = true } end
    local function order(rows)
      local plan = organize.arranged({ sessions = prepare(rows) })
      return ids(plan.sections[1].sessions)
    end
    local spawn = { ["naive:subagent"] = "spawn" }
    local function child(parent, status) return { parent = parent, links = spawn, status = status } end
    t.eq({ 1, 3, 4, 5 }, order({ {}, child(1), { parent = 1 }, { parent = 1 }, {} }))
    t.eq({ 1, 3, 4, 2, 6, 5 }, order({ {}, child(1), { parent = 1 }, { parent = 1 }, {}, child(2, "needs_input") }))
    t.eq({ 1, 3, 7, 4, 2, 6, 5 }, order({
      {}, child(1), { parent = 1 }, { parent = 1 }, {}, child(2, "needs_input"), child(3, "needs_input"),
    }))
    naive.ui.document_state = original
  end)

  t.it("open the project of the current session and list the others by name", function()
    local projects, settled = shape {
      { root = "/z" }, { root = "/b", active = true }, { root = "/a", stage = "settled" }, { root = "/b" },
    }
    t.eq({ { "b", false, { "Idle", { 2, 4 } } }, { "z", true, { "Idle", { 1 } } } }, projects)
    t.eq({ 3 }, settled)
  end)

  t.it("follow the sections and the groups of a plugin", function()
    local blocked = { name = "Blocked", folded = true, match = function(session) return session.blocked end }
    organize.add_section(blocked, "Working")
    organize.add_section(blocked, "Working")
    local sessions = { { blocked = true }, { status = "working" }, { root = "/b" } }
    t.eq({
      { "a", true, { "Blocked", { 1 } }, { "Working", { 2 } } }, { "b", true, { "Idle", { 3 } } },
    }, (shape(sessions)))
    t.eq(true, organize.folded(blocked))
    organize.fold(blocked)
    t.eq(false, organize.folded(blocked))
    organize.sections = { blocked }
    organize.group = function(session) return session.status, session.status end
    t.eq({
      { "done", true, { "Blocked", { 1 } }, { "Other", { 3 } } }, { "working", true, { "Other", { 2 } } },
    }, (shape(sessions)))
  end)

  t.it("prioritize blocked sessions across projects and keep working after ready in the picker", function()
    local sessions = prepare {
      { root = "/b" }, { root = "/a", active = true }, { root = "/b", status = "working" },
      { root = "/a", stage = "settled" }, { root = "/b", status = "needs_input" },
      { root = "/a", unread = true },
    }
    t.eq({ 5, 1, 2, 6, 3, 4 }, ids(organize.ordered(sessions)))
  end)

  t.it("arranges blocked first, ready by activity without jumping unread, older fold, and working shelf", function()
    local list = {}
    for i = 1, 19 do
      list[i] = {}
    end
    list[2].status = "needs_input"
    list[3].status = "working"
    list[4].unread = true
    list[5].active = true
    list[6].stage = "settled"
    local prepared = prepare(list)
    for i, s in ipairs(prepared) do s.updated_at = i end
    local plan = organize.arrange(prepared)
    local out = {}
    for _, section in ipairs(plan.sections) do
      out[#out + 1] = { section.id, ids(section.sessions) }
    end
    t.eq({
      { "inbox", { 2, 19, 18, 17, 16, 15, 14, 13, 12, 11, 10, 9, 8, 5, 4 } },
      { "older", { 7, 1 } },
      { "working", { 3 } },
    }, out)
    t.eq({ 6 }, ids(plan.settled))
  end)

  t.it("keeps parents and visible subagents together when arranging", function()
    local sessions = prepare {
      { updated_at = 1 },
      { parent = 1, status = "working", updated_at = 2 },
      { updated_at = 3 },
    }
    local plan = organize.arrange(sessions)
    t.eq({ "inbox", "working" }, { plan.sections[1].id, plan.sections[2].id })
    t.eq({ 3 }, ids(plan.sections[1].sessions))
    t.eq({ 1, 2 }, ids(plan.sections[2].sessions))
    sessions[2].status, sessions[2].finished = "needs_input", false
    plan = organize.arrange(sessions)
    t.eq(1, #plan.sections)
    t.eq({ 1, 2, 3 }, ids(plan.sections[1].sessions))
  end)

  t.it("follows a plugin arrange override in both the sidebar and session cycling", function(app)
    t.one_project()
    local original = organize.arrange
    organize.arrange = function(sessions)
      local plan = original(sessions)
      for _, section in ipairs(plan.sections) do
        table.sort(section.sessions, function(a, b) return a.id < b.id end)
      end
      return plan
    end
    app:restore { {}, {}, {} }
    t.eq({ 1, 1, 2, 2, 3, 3 }, app:list_ids("sessions"))
    t.eq(3, app:current().id)
    app:feed("]s")
    t.eq(1, app:current().id)
    app:feed("]s")
    t.eq(2, app:current().id)
    organize.arrange = original
  end)

  t.it("filters another project without leaving the session", function(app)
    app:restore { {}, {}, {} }
    t.eq({ 3, 3, 2, 2, 1, 1 }, app:list_ids("sessions"))
    app:feed("[p")
    t.eq({ 1, 1 }, app:list_ids("sessions"))
    t.eq(3, app:current().id)
    app:feed("]s")
    t.eq(1, app:current().id)
    t.eq({ 1, 1 }, app:list_ids("sessions"))
    app:feed("]p")
    t.eq({ 3, 3 }, app:list_ids("sessions"))
    app:feed("]p")
    t.eq({ 2, 2 }, app:list_ids("sessions"))
  end)
end)

local function projects(count)
  local sessions = {}
  for i = 1, count do sessions[i] = { title = "task " .. i } end
  return sessions
end

t.describe("Session picker", function()
  t.it("requires an open session", function(app)
    app:feed("<prefix>s")
    t.eq("No sessions yet", app:notice())
  end)

  t.it("keeps the most recent session first when browsing another project", function(app)
    local sessions = projects(3)
    sessions[1].updated_at = 10
    app:restore(sessions)
    t.eq(3, app:current().id)
    app:feed("[p")
    app:feed("<prefix>s")
    app:feed("<CR>")
    t.eq(1, app:current().id)
  end)

  t.it("keeps children with their parent and includes folded sessions", function(app)
    local sessions = projects(5)
    sessions[1].updated_at = 10
    sessions[2].stage = "settled"
    sessions[3].parent = 1
    sessions[4].stage = "settled"
    t.one_project()
    app:restore(sessions)
    t.eq({ 1, 3, 5 }, t.sessions(app))
    t.eq({ "section" }, app:list_ids("settled"))
    app:feed("<prefix>s")
    local rows = app:dialog(120, 40).rows
    for i, id in ipairs { 1, 3, 5, 4, 2 } do
      t.eq("task " .. id, rows[2 * i - 1]:match("task %d+$"))
    end
  end)

  t.it("lets a plugin override the default order", function(app)
    require("naive.pickers").session_order = function(a, b) return a.id < b.id end
    app:restore(projects(2))
    app:feed("<prefix>s")
    app:feed("<CR>")
    t.eq(1, app:current().id)
  end)

  t.it("formats repeated replies once per preview width and shows both", function(app)
    app:open("/work")
    app:turn("First", "**Done**")
    app:turn("Second", "**Done**")
    local markdown = naive.ui.markdown
    local calls = 0
    naive.ui.markdown = function(text, ...)
      if text == "**Done**" then calls = calls + 1 end
      return markdown(text, ...)
    end
    app:feed("<prefix>s")
    local preview = app:dialog(180, 48).preview
    local _, count = table.concat(preview, "\n"):gsub("Done", "")
    t.eq(2, count)
    t.eq(1, calls)
    app:dialog(80, 24)
    t.eq(2, calls)
  end)

  t.it("keeps its size while filtering and moves the preview on resize", function(app)
    app:restore(projects(2))
    app:feed("<prefix>s")
    local wide = app:dialog(180, 48)
    t.eq({ 158, 38 }, { wide.width, wide.height })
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
      app:feed("<prefix>s")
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
  t.one_project()
  app:restore(projects(4))
  app:feed("]s")
  app:feed("]s")
  app:select("sessions", 4)
  for _, step in ipairs { { 4, { 3, 2, 1 } }, { 3, { 2, 1 } } } do
    app:feed("gs")
    t.eq("Settled · task " .. step[1], app:notice())
    t.eq(step[2], t.sessions(app))
    t.eq(2, app:current().id)
    t.eq("sessions", app:focused())
  end
  app:select("settled", "section")
  app:feed("gD")
  t.eq(nil, app:dialog())
  t.eq("Move to a session first", app:notice())
end)

t.describe("Smart picker and pending request cycling", function()
  t.it("lists sessions before unopened projects and opens either", function(app)
    require("naive.projects").sources = {
      function(done) done({ "/work/project-1", "/work/fresh" }) end,
    }
    app:restore(projects(2))
    app:feed("<leader><leader>")
    local dialog = app:dialog(140, 36)
    local joined = table.concat(dialog.rows, "\n")
    assert(joined:find("task 2", 1, true) and joined:find("fresh", 1, true), joined)
    assert(not joined:find("project-1 · project", 1, true), joined)
    app:filter("task 1")
    app:feed("<CR>")
    t.eq(1, app:current().id)
    local create, created = naive.sessions.create, nil
    naive.sessions.create = function(opts) created = opts end
    app:feed("<leader><leader>")
    app:filter("fresh")
    app:feed("<CR>")
    naive.sessions.create = create
    t.eq("/work/fresh", created and created.cwd)
  end)

  t.it("orders the smart picker by recent visits with the current session last", function(app)
    require("naive.projects").sources = { function(done) done({}) end }
    app:restore { { title = "First", visited = 10 }, { title = "Second", visited = 20 }, { title = "Third", visited = 30 } }
    t.eq(3, app:current().id)
    app:feed("<leader><leader>")
    app:feed("<CR>")
    t.eq(2, app:current().id)
    app:feed("<leader><leader>")
    app:feed("<CR>")
    t.eq(3, app:current().id)
  end)

  t.it("cycles sessions with pending requests across projects", function(app)
    app:restore { { title = "Idle" }, { title = "First" }, { title = "Second" } }
    local list = naive.sessions.list
    naive.sessions.list = function(opts)
      local items = list(opts)
      for _, s in ipairs(items) do
        if s.id == 2 or s.id == 3 then
          s.requests = { { id = "r" .. s.id, kind = "approval", title = "Run?", actions = {} } }
        end
      end
      return items
    end
    app:feed("]r")
    t.eq(2, app:current().id)
    app:feed("]r")
    t.eq(3, app:current().id)
    app:feed("[r")
    t.eq(2, app:current().id)
    naive.sessions.list = list
    app:feed("]r")
    t.eq("No pending requests", app:notice())
  end)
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

local matching
naive.keymap.set("n", "ZL", function()
  naive.sessions.set_link(1, "example.job:a", "ready")
  naive.sessions.set_link(1, "other", "kept")
  naive.sessions.set_link(2, "exampleXjob:b", "ignored")
  naive.sessions.set_link(3, "example.job:c", "ready")
end)
naive.keymap.set("n", "ZF", function()
  matching = naive.sessions.list({ writable = true, link_prefix = "example.job:" })
end)

t.it("filters sessions by literal link prefix and keeps all matching owners' links", function(app)
  app:restore { {}, {}, {}, {} }
  app:feed("ZL")
  app:feed("ZF")
  t.eq(2, #matching)
  t.eq(1, matching[1].id)
  t.eq("kept", matching[1].links.other)
  t.eq(3, matching[2].id)
end)

  t.it("prioritizes conflict badges and project tags over routine details on narrow rows", function(app)
    local rows_ui = require("naive.ui.rows")
    local ui = require("naive.ui")
    local res = naive.resources.create {
      title = "Rows",
      render = function(win) return ui.document { key = "body", buffer = win.primary } end,
    }
    local view = rows_ui.view(res, "test")
    local pr = ui.span("#42", "sidebar.detail")
    local term = ui.span(" >_ 2", "sidebar.detail")
    local conflict = ui.span(" #7!", "warning")
    conflict.priority = 3
    local project = ui.span(" billing", "muted")
    project.priority = 2
    local row = {
      id = "1",
      prefix = { ui.span("  · ", "muted") },
      text = { ui.span("Migrate invoices table v3", "text") },
      right = { pr, term, conflict, project },
      min_text = 12,
    }
    naive.ui.root(function() return view:document({ row }, { key = "test", title = "Rows" }) end)
    local pane = app:panes(30, 6)[1]
    local line = pane.rows[1].text
    assert(line:find("#7!", 1, true) and line:find("billing", 1, true), line)
    assert(not line:find(">_ 2", 1, true) and not line:find("#42", 1, true), line)
    local narrow = app:panes(22, 6)[1].rows[1].text
    assert(narrow:find("#7!", 1, true) and not narrow:find("billing", 1, true), narrow)
  end)

  t.it("freezes sidebar order while focused and applies updates when focus leaves", function()
    local organize = require("naive.sessions")
    local focused = "sessions"
    local original = naive.ui.document_state
    naive.ui.document_state = function(reader) return { focused = focused == reader } end
    local s1 = { id = 1, root = "/a", project = "a", status = "done", finished = true, updated_at = 10, links = {} }
    local s2 = { id = 2, root = "/a", project = "a", status = "done", finished = true, updated_at = 20, links = {} }
    local first = organize.arranged({ sessions = { s1, s2 } })
    t.eq({ 2, 1 }, { first.sections[1].sessions[1].id, first.sections[1].sessions[2].id })
    local s1_new = { id = 1, root = "/a", project = "a", status = "done", finished = true, updated_at = 999, links = {} }
    local s2_new = { id = 2, root = "/a", project = "a", status = "done", finished = true, updated_at = 20, links = {} }
    local frozen_plan = organize.arranged({ sessions = { s1_new, s2_new } })
    t.eq({ 2, 1 }, { frozen_plan.sections[1].sessions[1].id, frozen_plan.sections[1].sessions[2].id })
    focused = nil
    local unfrozen = organize.arranged({ sessions = { s1_new, s2_new } })
    t.eq({ 1, 2 }, { unfrozen.sections[1].sessions[1].id, unfrozen.sections[1].sessions[2].id })

    local win = { state = {}, key = function(_, name) return "@window:9:" .. name end }
    focused = "@window:9:sessions"
    local snap1 = { s1, s2 }
    local side1 = organize.arranged({ sessions = snap1 })
    local win1 = organize.arranged({ sessions = snap1, window = win })
    t.eq({ 2, 1 }, { side1.sections[1].sessions[1].id, side1.sections[1].sessions[2].id })
    t.eq({ 2, 1 }, { win1.sections[1].sessions[1].id, win1.sections[1].sessions[2].id })
    local snap2 = { s1_new, s2_new }
    local side2 = organize.arranged({ sessions = snap2 })
    local win2 = organize.arranged({ sessions = snap2, window = win })
    t.eq({ 1, 2 }, { side2.sections[1].sessions[1].id, side2.sections[1].sessions[2].id })
    t.eq({ 2, 1 }, { win2.sections[1].sessions[1].id, win2.sections[1].sessions[2].id })

    naive.ui.document_state = original
  end)

  t.it("keeps newly displayed sessions in order across updates and section changes", function()
    local organize = require("naive.sessions")
    local original = naive.ui.document_state
    naive.ui.document_state = function() return { focused = true } end
    local function order(sessions)
      local plan = organize.arranged({ sessions = sessions })
      local rows = {}
      for _, section in ipairs(plan.sections) do
        for _, session in ipairs(section.sessions) do
          rows[#rows + 1] = section.id .. ":" .. session.id
        end
      end
      return rows
    end
    local first = { id = 1, root = "/a", project = "a", status = "done", updated_at = 10, links = {} }
    local second = { id = 2, root = "/a", project = "a", status = "working", updated_at = 20, links = {} }
    local third = { id = 3, root = "/a", project = "a", status = "working", updated_at = 30, links = {} }
    t.eq({ "inbox:1" }, order({ first }))
    local expected = { "inbox:1", "working:3", "working:2" }
    t.eq(expected, order({ first, second, third }))
    second.updated_at = 40
    t.eq(expected, order({ first, second, third }))
    second.status, second.finished = "done", true
    t.eq(expected, order({ first, second, third }))
    naive.ui.document_state = original
  end)

  t.it("groups the sidebar and settled list once per snapshot", function()
  local organize = require("naive.sessions")
  local calls = 0
  local arrange = organize.arrange
  organize.arrange = function(sessions)
    calls = calls + 1
    return arrange(sessions)
  end
  local ctx = { height = 24, sessions = { { id = 1, stage = "settled", root = "/work", project = "work" } } }
  require("naive.components.sidebar")(ctx)
  assert(require("naive.components.settled")(ctx))
  t.eq(1, calls)
  ctx.sessions = {}
  assert(not require("naive.components.settled")(ctx))
  t.eq(2, calls)
end)
