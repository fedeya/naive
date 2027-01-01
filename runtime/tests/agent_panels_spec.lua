local t = require("test")
local agent_panels = require("naive.agent_panels")

local function find_tool(name, cwd)
  for _, tool in ipairs(naive.tools.list(cwd or "/one")) do
    if tool.name == name then
      return tool
    end
  end
end

t.it("registers open_panel with conservative instructions, annotations and dynamic panel schema", function(app)
  app:open("/one")
  local tool = assert(find_tool("open_panel"))
  t.eq(true, tool.annotations.readOnlyHint)
  t.eq(false, tool.annotations.destructiveHint)
  t.eq(true, tool.annotations.idempotentHint)
  t.eq(false, tool.annotations.openWorldHint)
  t.eq({ "diff", "pull_request" }, tool.inputSchema.properties.panel.enum)

  local _, instructions = naive.tools.describe(app:current())
  assert(instructions:find("open_panel", 1, true), instructions)
  assert(instructions:find("Do not open panels proactively", 1, true), instructions)

  local remove = agent_panels.register("board", {
    scheme = "board",
    description = "Project Kanban board.",
    target = "Optional column name.",
    resolve = function(ctx, target)
      return "board://" .. ctx.project .. (target and "/" .. target or "")
    end,
  })
  local updated = assert(find_tool("open_panel"))
  t.eq({ "board", "diff", "pull_request" }, updated.inputSchema.properties.panel.enum)
  assert(updated.description:find("board: Project Kanban board.", 1, true), updated.description)
  remove()
  t.eq({ "diff", "pull_request" }, assert(find_tool("open_panel")).inputSchema.properties.panel.enum)
end)

t.it("resolves diff, pull_request and third-party panel targets and validates errors", function()
  local sessions = {
    { id = 1, uuid = "s1", project = "one", root = "/one", cwd = "/one", links = {} },
  }
  local emitted = {}
  local original_list = naive.sessions.list
  local original_emit = naive.bridge.emit
  local original_defer = naive.defer
  naive.sessions.list = function(opts)
    if opts and opts.id then
      return { sessions[opts.id] }
    end
    return sessions
  end
  naive.bridge.emit = function(topic, payload)
    emitted[#emitted + 1] = { topic = topic, payload = payload }
  end
  naive.defer = function(_, fn)
    fn()
  end
  local cleanup <close> = setmetatable({}, {
    __close = function()
      naive.sessions.list = original_list
      naive.bridge.emit = original_emit
      naive.defer = original_defer
    end,
  })

  local session = sessions[1]
  local res = naive.tools.call(session, nil, "open_panel", { panel = "diff" })
  t.eq({ panel = "diff", uri = "diff://unstaged", opened = true }, res)
  t.eq("naive.panel.open", emitted[#emitted].topic)
  t.eq("diff://unstaged", emitted[#emitted].payload.uri)
  t.eq("s1", emitted[#emitted].payload.session)

  t.eq("diff://staged", naive.tools.call(session, nil, "open_panel", { panel = "diff", target = "--staged" }).uri)
  t.eq(
    "diff://base/origin%2Fmain",
    naive.tools.call(session, nil, "open_panel", { panel = "diff", target = "origin/main" }).uri
  )
  assert(not pcall(naive.tools.call, session, nil, "open_panel", { panel = "diff", target = "bad\nref" }))

  assert(not pcall(naive.tools.call, session, nil, "open_panel", { panel = "pull_request" }))
  t.eq(
    "github://fedeya/naive/pull/355",
    naive.tools.call(
      session,
      nil,
      "open_panel",
      { panel = "pull_request", target = "https://github.com/fedeya/naive/pull/355" }
    ).uri
  )
  assert(not pcall(naive.tools.call, session, nil, "open_panel", { panel = "pull_request", target = "not-a-pr" }))

  session.links["https://github.com/fedeya/naive/pull/42"] = "open"
  t.eq("github://fedeya/naive/pull/42", naive.tools.call(session, nil, "open_panel", { panel = "pull_request" }).uri)

  session.links["https://github.com/fedeya/naive/pull/43"] = "open"
  assert(not pcall(naive.tools.call, session, nil, "open_panel", { panel = "pull_request" }))

  assert(not pcall(naive.tools.call, session, nil, "open_panel", { panel = "unknown" }))
  assert(not pcall(naive.tools.call, session, nil, "open_panel", { panel = "diff", extra = true }))
end)

t.it("keeps open_panel removed after later panel registrations", function(app)
  app:open("/one")
  naive.tools.remove("open_panel")
  t.eq(nil, find_tool("open_panel"))
  local remove = agent_panels.register("late", {
    scheme = "late",
    description = "Late panel.",
    resolve = function()
      return "late://1"
    end,
  })
  t.eq(nil, find_tool("open_panel"))
  remove()
end)

t.it("ignores unregistered URI schemes on the client bridge", function()
  local opened = 0
  local original_open = naive.windows.open
  naive.windows.open = function()
    opened = opened + 1
  end
  local cleanup <close> = setmetatable({}, {
    __close = function()
      naive.windows.open = original_open
    end,
  })
  naive.bridge.emit("naive.panel.open", { session = "s1", uri = "terminal://999", panel = "terminal" })
  t.eq(0, opened)
end)
