local t = require("test")
local projects = require("naive.projects")
projects.sources = {}

local function run(app, command)
  app:feed(":")
  app:filter(command)
  app:feed("<CR>")
end

local pending
naive.keymap.set("n", "Z", function()
  pending()
end)

---@param app TestApp
---@param action fun()
local function act(app, action)
  pending = action
  app:feed("Z")
end

---@param app TestApp
---@param id integer
local function visit(app, id)
  act(app, function()
    naive.sessions.focus(id)
  end)
end

local function rows(app)
  return table.concat(app:dialog().rows, "\n")
end

---@param sessions table[]
---@param active integer
local function sidebar(sessions, active)
  local ctx = { sessions = sessions, active = active, width = 40 }
  local module = require("naive.session_rows")
  local mount, items = module.mount, nil
  module.mount = function(where, key, rows, opts)
    items = rows
    return mount(where, key, rows, opts)
  end
  local view = require("naive.components.sidebar")(ctx)
  module.mount = mount
  assert(items and view[2].kind == "document")
  local lines = {}
  for _, item in ipairs(items) do
    local text = ""
    for _, part in ipairs { "prefix", "text", "trail", "right" } do
      for _, span in ipairs(item[part] or {}) do text = text .. span.text end
    end
    lines[#lines + 1] = { tonumber(item.id) or item.id, (text:gsub("%s+", " ")) }
  end
  return lines, { items = items, heading = view[1][1].text()[1][1].text }
end

local function ids(lines)
  local result = {}
  for i, line in ipairs(lines) do
    result[i] = line[1]
  end
  return result
end

local function session(id, host, more)
  local value = {
    id = id,
    host = host,
    cwd = "/work",
    root = "/work",
    project = "work",
    title = "Task " .. id,
    provider = "codex",
    status = "done",
    links = {},
    requests = {},
    options = {},
    updated_at = id,
    visited = 0,
  }
  for key, item in pairs(more or {}) do
    value[key] = item
  end
  return value
end

t.describe("Sidebar", function()
  t.it("stays the same without another computer", function()
    local lines, list = sidebar({ session(1, nil, { active = true }), session(2) }, 1)
    t.eq({ "project:/work", "section:/work:Idle", 2, 1 }, ids(lines))
    t.eq("  Sessions  2", list.heading)
    for _, line in ipairs(lines) do
      assert(not line[2]:find("This computer"), line[2])
    end
  end)

  t.it("keeps the same path of two computers apart", function(app)
    app:mount("studio")
    local sessions = {
      session(1, nil, { active = true }),
      session(2, "studio", { status = "needs_input" }),
      session(3, "studio", { unread = true }),
    }
    local lines, list = sidebar(sessions, 1)
    t.eq({
      "host:",
      "project:/work",
      "section:/work:Idle",
      1,
      "host:studio",
      "project:studio:/work",
    }, ids(lines))
    assert(lines[1][2]:find("This computer"), lines[1][2])
    assert(lines[5][2]:find("studio"), lines[5][2])
    assert(lines[5][2]:find("2"), lines[5][2])
    t.eq("  Sessions  3", list.heading)

    list.items[5].on_activate()
    t.eq({ "host:", "project:/work", "section:/work:Idle", 1, "host:studio" }, ids((sidebar(sessions, 1))))
  end)

  t.it("names a computer that has no sessions yet", function(app)
    app:mount("studio")
    t.eq(
      { "host:", "project:/work", "section:/work:Idle", 1, "host:studio" },
      ids((sidebar({ session(1, nil, { active = true }) }, 1)))
    )
  end)

  t.it("does not lengthen a project's name for one on another computer", function(app)
    app:open("/work/api")
    local remote = app:mount("studio", { { cwd = "/srv/api" }, { cwd = "/srv/old/api" } })
    t.eq("api", app:current().project)
    visit(app, remote[1])
    t.eq("srv/api", app:current().project)
    local names = {}
    act(app, function()
      for _, item in ipairs(naive.sessions.list()) do
        names[#names + 1] = item.project
      end
    end)
    t.eq({ "api", "srv/api", "old/api" }, names)
  end)

  t.it("moves between computers with the session keys", function(app)
    app:open("/work")
    local remote = app:mount("studio", { { cwd = "/work", title = "Render" } })[1]
    visit(app, remote)
    t.eq("studio", app:current().host)
    act(app, function()
      require("naive.sessions").fold({ key = "/work" }, false)
    end)
    app:feed("[s")
    t.eq(nil, app:current().host)
    app:feed("]p")
    t.eq(
      { "host:", "project:/work", 1, "host:studio", "project:studio:/work", "section:studio:/work:Idle", remote },
      app:list_ids("sessions")
    )
  end)
end)

t.it("reaches the sessions of a folded computer once the last other one leaves", function(app)
  t.one_project()
  app:restore { {}, {} }
  app:mount("studio")
  act(app, function()
    require("naive.sessions").fold({ computer = false }, true)
  end)
  local active = app:current().id
  app:feed("[s")
  t.eq(active, app:current().id)
  act(app, function()
    naive.hosts._changed("studio", nil, "Disconnected")
  end)
  app:feed("[s")
  assert(app:current().id ~= active)
end)

t.describe("Status line", function()
  local statusline = require("naive.components.statusline")
  local function text(host, width, others, terminals)
    naive.g.statusline_git = false
    local current = session(1, host, { active = true, ready = true })
    local node = statusline {
      active = 1,
      session = current,
      sessions = { current, table.unpack(others or {}) },
      terminals = terminals or {},
      surfaces = { mode = 1, statusline = 2 },
      width = width,
      height = 24,
    }
    local result = ""
    for _, part in ipairs(node) do
      for _, line in ipairs(part.text or {}) do
        for _, span in ipairs(line) do
          result = result .. span.text
        end
      end
    end
    return result
  end

  t.it("names the computer that a prompt reaches", function()
    assert(not text(nil, 120):find("@", 1, true))
    assert(text("studio", 120):find("@studio", 1, true))
    assert(text("studio", 60):find("@studio", 1, true))
    t.eq(" @studio ", text("studio", 40))
    t.eq("", text(nil, 40))
  end)

  t.it("keeps the computer at any width, next to requests and terminals", function()
    local others = { session(2, nil, { status = "needs_input" }) }
    for _, width in ipairs { 54, 70, 80, 120 } do
      local line = text("studio", width, others, { {} })
      assert(line:find("@studio", 1, true), width .. " " .. line)
    end
    assert(not text("studio", 70, others, { {} }):find("Done", 1, true))
    assert(text("studio", 24):find("@", 1, true))
  end)

  t.it("names the computer of the focused terminal", function()
    naive.terminals.current = function()
      return { host = "lab" }
    end
    assert(text(nil, 120):find("@lab", 1, true))
    naive.terminals.current = function()
      return {}
    end
    assert(not text("studio", 120):find("@", 1, true))
  end)
end)

t.describe("Projects", function()
  local created
  local function capture()
    created = nil
    naive.sessions.create = function(opts)
      created = opts
    end
  end

  t.it("discovers on every computer at once and keeps their paths apart", function(app)
    app:mount("studio")
    local asked = {}
    projects.sources = {
      projects.on_hosts(function(done, opts)
        asked[#asked + 1] = opts.host or "local"
        done { "/work/app" }
      end),
      function(done, opts)
        t.eq(nil, opts.host)
        done { "/local/only" }
      end,
    }
    capture()
    run(app, "new")
    t.eq({ "local", "studio" }, asked)
    local text = rows(app)
    for _, label in ipairs { "app · studio", "No project · studio", "/local/only" } do
      assert(text:find(label, 1, true), text)
    end
    app:filter("app studio")
    app:feed("<CR>")
    t.eq("/work/app", created.cwd)
    t.eq("studio", created.host)
    app:close()

    run(app, "new")
    app:filter("/srv/api")
    text = rows(app)
    assert(text:find("api · studio", 1, true), text)
    app:feed("<CR>")
    t.eq("/srv/api", created.cwd)
    t.eq(nil, created.host)
  end)

  t.it("offers projects here for options that were checked against the agent here", function(app)
    app:mount("studio")
    projects.sources = {
      projects.on_hosts(function(done, opts)
        done { opts.host and "/there" or "/here" }
      end),
    }
    naive.sessions.options = function()
      return { { id = "model", name = "Model", value = "fast", choices = { { id = "fast", label = "Fast" } } } }
    end
    capture()
    run(app, "new model=fast")
    assert(rows(app):find("/here", 1, true), rows(app))
    assert(not rows(app):find("studio", 1, true), rows(app))
    app:filter("here")
    app:feed("<CR>")
    t.eq({ "/here", nil, { model = "fast" } }, { created.cwd, created.host, created.options })
    app:close()
    run(app, "new agent=codex model=fast host=studio")
    assert(rows(app):find("/there", 1, true), rows(app))
    assert(not rows(app):find("/here", 1, true), rows(app))
  end)

  t.it("keeps the list of one computer for callers that did not ask for more", function(app)
    app:mount("studio", { { cwd = "/remote" } })
    projects.sources = {
      projects.on_hosts(function(done, opts)
        done { opts.host and "/there" or "/here" }
      end),
    }
    local function paths(opts)
      local found = {}
      naive.projects.list(function(items)
        for _, item in ipairs(items) do
          found[#found + 1] = (item.host or "") .. item.path
        end
      end, opts)
      return found
    end
    naive.commands.add("probe", function()
      created = { paths(), paths { host = "studio" }, paths { host = true } }
    end)
    run(app, "probe")
    t.eq({
      { "/here" },
      { "studio/remote", "studio/there" },
      { "studio/remote", "/here", "studio/there" },
    }, created)
  end)

  t.it("does not wait for a computer that never answers", function(app)
    app:mount("studio")
    local give_up
    naive.defer = function(ms, run)
      if ms == projects.timeout then
        give_up = run
      end
    end
    projects.sources = {
      projects.on_hosts(function(done, opts)
        if not opts.host then
          done { "/here" }
        end
      end),
    }
    local found
    naive.commands.add("probe", function()
      naive.projects.list(function(items)
        found = items
      end, { host = true })
    end)
    run(app, "probe")
    t.eq(nil, found)
    act(app, give_up)
    t.eq("/here", found[1].path)
    t.eq(1, #found)
  end)

  t.it("lets the computer that runs a session decide on its directory", function(app)
    app:mount("studio")
    local checkouts = require("naive.checkouts")
    t.eq(false, (naive.bridge.call("checkouts.prepares")))
    capture()
    local answer, reason = true, nil
    naive.bridge.call = function(method, _, _, peer)
      t.eq({ "checkouts.prepares", "studio" }, { method, peer.host })
      return answer, reason
    end
    run(app, "new host=studio project=/tmp")
    t.eq({ "/tmp", "studio", true }, { created.cwd, created.host, created.prepare })
    checkouts.create = checkouts.git()
    answer = false
    run(app, "new project=/tmp host=studio")
    t.eq({ "/tmp", "studio", false }, { created.cwd, created.host, created.prepare })
    run(app, "new project=/tmp")
    t.eq({ nil, true }, { created.host, created.prepare })
    created, answer, reason = nil, nil, "The connection was lost"
    run(app, "new host=studio project=/tmp")
    t.eq(nil, created)
    t.eq("Cannot start a session on studio · The connection was lost", app:notice())
  end)

  t.it("asks the daemon for its own checkout source", function()
    local checkouts = require("naive.checkouts")
    checkouts.create = checkouts.git()
    t.eq(true, (naive.bridge.call("checkouts.prepares")))
  end)

  t.it("looks for a project on the computer given after it", function(app)
    app:mount("studio")
    projects.sources = {
      projects.on_hosts(function(done, opts)
        done(opts.host and { "/srv/app", "/srv/far" } or { "/home/app", "/home/near" })
      end),
    }
    capture()
    run(app, "new project=app host=studio")
    t.eq({ "/srv/app", "studio" }, { created.cwd, created.host })
    run(app, "new project=app host=local")
    t.eq({ "/home/app", nil }, { created.cwd, created.host })
    run(app, "new project=far host=studio")
    t.eq("/srv/far", created.cwd)
    app:feed(":")
    app:filter("new project=far ")
    assert(rows(app):find("host", 1, true), rows(app))
    app:filter("new project=near host=")
    assert(rows(app):find("Unknown project · near", 1, true), rows(app))
    created = nil
    app:filter("new project=near host=studio")
    t.eq("   Unknown project · near", rows(app))
    app:feed("<CR>")
    t.eq(nil, created)
  end)

  t.it("checks an agent on the computer given after it", function(app)
    app:mount("studio")
    local list = naive.backends.list
    naive.backends.list = function(host)
      return host == "studio" and { "remote-only" } or list()
    end
    capture()
    run(app, "new agent=remote-only project=/tmp host=studio")
    t.eq({ "remote-only", "studio" }, { created.backend, created.host })
    created = nil
    run(app, "new agent=codex project=/tmp host=studio")
    t.eq(nil, created)
  end)

  t.it("starts an agent for its options only once the computer is clear", function(app)
    app:mount("studio")
    app:mount("studio-2")
    local loaded, asked = {}, {}
    naive.sessions.options = function(_, _, _, opts)
      local choices = { { id = "fast", label = "Fast" } }
      return loaded[opts.host] and { { id = "model", name = "Model", value = "fast", choices = choices } } or {}
    end
    local connect = naive.sessions.connect
    naive.sessions.connect = function(name, opts)
      asked[#asked + 1] = opts.host or "local"
      return connect(name, opts)
    end
    capture()
    app:feed(":")
    app:filter("new agent=codex model=fast project=/tmp host=")
    for _, label in ipairs { "local", "studio", "studio-2", "has not listed its options yet" } do
      assert(rows(app):find(label, 1, true), rows(app))
    end
    app:filter("new agent=codex model=fast project=/tmp host=stu")
    t.eq({}, asked)
    app:filter("new agent=codex model=fast project=/tmp host=lo")
    t.eq({ "local" }, asked)
    app:filter("new agent=codex model=fast project=/tmp host=studio")
    t.eq({ "local", "studio" }, asked)
    loaded.studio = true
    app:filter("new agent=codex model=fast project=/tmp host=studi")
    app:filter("new agent=codex model=fast project=/tmp host=studio")
    app:feed("<CR>")
    t.eq({ "studio", { model = "fast" } }, { created.host, created.options })
    t.eq({ "local", "studio" }, asked)
  end)

  t.it("takes local for this computer whatever the others are called", function(app)
    app:mount("local")
    capture()
    run(app, "new host=local project=/tmp")
    t.eq({ "/tmp", nil }, { created.cwd, created.host })
    run(app, "new project=/tmp host=local")
    t.eq({ "/tmp", nil }, { created.cwd, created.host })
  end)

  t.it("creates scratch sessions on the computer in view or the one given", function(app)
    app:open("/work")
    local remote = app:mount("studio", { { cwd = "/work" } })[1]
    capture()
    local asked = {}
    naive.bridge.call = function(method, _, _, peer)
      t.eq("naive.projects.scratch", method)
      asked[#asked + 1] = peer.host or "local"
      return "/scratch/1"
    end
    run(app, "scratch")
    t.eq(nil, created.host)
    run(app, "scratch host=studio")
    t.eq("studio", created.host)
    visit(app, remote)
    run(app, "scratch")
    t.eq("studio", created.host)
    run(app, "scratch host=local")
    t.eq(nil, created.host)
    t.eq({ "local", "studio", "studio", "local" }, asked)
  end)
end)

t.describe("Agents", function()
  t.it("offers those of the session's computer for :agent and those here for :new", function(app)
    app:open("/work")
    local remote = app:mount("studio", { { cwd = "/work" } })[1]
    local list = naive.backends.list
    naive.backends.list = function(host)
      return host == "studio" and { "remote-only" } or list()
    end
    visit(app, remote)
    app:feed(":")
    app:filter("agent ")
    assert(rows(app):find("remote-only", 1, true), rows(app))
    assert(not rows(app):find("codex", 1, true), rows(app))
    app:filter("new agent=")
    assert(rows(app):find("codex", 1, true), rows(app))
    assert(not rows(app):find("remote-only", 1, true), rows(app))
    app:filter("new host=studio agent=")
    assert(rows(app):find("remote-only", 1, true), rows(app))
    app:close()
    run(app, "agent")
    assert(rows(app):lower():find("remote-only", 1, true), rows(app))
  end)
end)
