local t = require("test")

t.it("shows bundled tools and instructions in the agent inspectors", function(app)
  app:open("/one")
  for _, entry in ipairs {
    { "tools", "link_pull_request" },
    { "instructions", "You are running in Naive" },
  } do
    app:feed(":")
    app:filter(entry[1])
    app:feed("<CR>")
    local rows = table.concat(app:dialog().rows, "\n")
    assert(rows:find(entry[2], 1, true), rows)
    app:feed("<CR>")
  end
end)

local function check_removed(app)
  app:open("/one")
  local tools, instructions = require("naive.tools").describe(app:current())
  assert(not (instructions or ""):find("link_pull_request"))
  for _, tool in ipairs(tools) do assert(tool.name ~= "link_pull_request") end
end

t.it("disabling MCP removes tools and their instructions", function(app)
  naive.g.mcp = false
  check_removed(app)
end)

t.it("removing a tool also removes its instructions", function(app)
  naive.tools.remove("link_pull_request")
  check_removed(app)
end)

t.it("prefers native stacks for dependent PRs and keeps the merge decision with the user", function(app)
  app:open("/one")
  local _, instructions = naive.tools.describe(app:current())
  assert(instructions:find("gh stack link", 1, true))
  assert(instructions:find("bottom to top", 1, true))
  assert(instructions:find("Only merge on explicit request", 1, true))
end)

t.it("serializes MCP annotations and rejects invalid fields at registration", function(app)
  app:open("/one")
  naive.tools.register("annotated_probe", {
    description = "Inspect state",
    annotations = { title = "Probe", read_only = true, destructive = false, idempotent = true, open_world = false },
    run = function() return "ok" end,
  })
  local tools = naive.tools.list("/one")
  local probe, read_session
  for _, tool in ipairs(tools) do
    if tool.name == "annotated_probe" then probe = tool end
    if tool.name == "read_session" then read_session = tool end
  end
  t.eq({ title = "Probe", readOnlyHint = true, destructiveHint = false, idempotentHint = true, openWorldHint = false },
    probe.annotations)
  t.eq(true, read_session.annotations.readOnlyHint)
  t.eq(false, read_session.annotations.destructiveHint)
  assert(not pcall(naive.tools.register, "bad_ann", {
    description = "Bad", annotations = { unknown_flag = true }, run = function() end,
  }))
  assert(not pcall(naive.tools.register, "bad_ann_type", {
    description = "Bad", annotations = { read_only = "yes" }, run = function() end,
  }))
end)

t.it("includes runtime identity and orchestration guardrails in bundled instructions", function(app)
  app:open("/one")
  local session = app:current()
  session.provider = "codex"
  local _, instructions = naive.tools.describe(session, "gpt-5.4")
  assert(instructions:find("You are running in Naive through codex (gpt-5.4).", 1, true), instructions)
  assert(instructions:find("Ordinary coding tasks need no Naive tools.", 1, true), instructions)
  assert(instructions:find("look back past a compaction", 1, true), instructions)
  assert(instructions:find("do not delegate subagents", 1, true), instructions)
  assert(instructions:find("falling back silently", 1, true), instructions)
  assert(instructions:find("gh --watch", 1, true), instructions)
  assert(instructions:find("unwatch_pull_request", 1, true), instructions)
end)

t.it("checks the advertised schema before running a plugin tool", function(app)
  app:open("/one")
  local calls = 0
  naive.tools.register("probe", {
    description = "Check arguments",
    input_schema = {
      type = "object", required = { "enabled" }, additionalProperties = false,
      properties = {
        enabled = { type = "boolean" },
        label = { type = "string", minLength = 1, maxLength = 2 },
        options = { type = "object", additionalProperties = { type = "string" } },
        days = { type = "array", minItems = 1, maxItems = 2,
          items = { type = "integer", minimum = 1, maximum = 7 } },
        mode = { type = "string", enum = { "left", "right" } },
      },
    },
    run = function() calls = calls + 1 end,
  })
  local function call(args) return naive.tools.call(app:current(), nil, "probe", args) end
  local function reject(args, reason)
    local ok, err = pcall(call, args)
    assert(not ok and err:find(reason, 1, true), tostring(err))
  end
  reject({}, "Expected enabled")
  reject({ enabled = false, extra = true }, "Unknown argument: extra")
  reject({ enabled = 0 }, "Invalid enabled")
  reject({ enabled = false, mode = "other" }, "Invalid mode")
  reject({ enabled = false, options = { key = 1 } }, "Invalid key")
  reject({ enabled = true, options = naive.json.decode("[]") }, "Invalid options")
  for _, days in ipairs({ {}, { 0 }, { 8 }, { 1.5 }, { 1, 2, 3 }, { [2] = 3 }, { day = 1 } }) do
    reject({ enabled = true, days = days }, "Invalid days")
  end
  reject({ enabled = false, label = "" }, "Invalid label")
  reject({ enabled = false, label = "abc" }, "Invalid label")
  reject({ enabled = false, label = string.char(255) }, "Invalid label")
  t.eq(0, calls)
  call({ enabled = false, mode = "left", label = "é界", options = { key = "one" }, days = { 1, 7 } })
  t.eq(1, calls)
  for _, case in ipairs({
    { "list_links", { extra = true }, "Unknown argument: extra" },
    { "pull_request_read", { include = { "typo" } }, "Invalid include" },
    { "list_sessions", { project = "  " }, "Invalid project" },
    { "delegate_task", {}, "Expected task" },
    { "import_sessions", { ids = { 1 } }, "Invalid ids" },
  }) do
    local ok, err = pcall(naive.tools.call, app:current(), nil, case[1], case[2])
    assert(not ok and err:find(case[3], 1, true), tostring(err))
  end
end)

t.it("keeps tool and schedule registrations across module reloads", function(app)
  app:open("/one")
  naive.tools.register("reload_probe", { description = "Probe", run = function() return "kept" end })
  local schedules = require("naive.schedules")
  local added = schedules.added
  schedules.register("probe", { run = function() end, describe = function() return "kept" end })
  package.loaded["naive.schedules"], package.loaded["naive.tools"] = nil, nil
  local reloaded = require("naive.schedules")
  assert(reloaded == schedules and reloaded.added == added)
  t.eq("kept", reloaded.describe({ action = "probe", next = 1 }).what)
  t.eq("kept", require("naive.tools").call(app:current(), nil, "reload_probe", {}))
end)

t.it("accepts each declared tool argument type with its own constraints", function(app)
  app:open("/one")
  local calls = 0
  naive.tools.register("union_probe", {
    description = "Check union types",
    input_schema = {
      type = "object",
      properties = {
        label = { type = { "string", "null" } },
        mode = { type = { "string", "null" }, enum = { "left", naive.json.null } },
        choice = { type = { "integer", "string" }, minimum = 1, maximum = 3, minLength = 2, maxLength = 4 },
        items = { type = { "object", "array" }, items = { type = "boolean" }, required = { "id" } },
        empty = { type = {} },
        malformed = { type = false },
      },
    },
    run = function(_, args)
      calls = calls + 1
      return args
    end,
  })
  local function call(args) return naive.tools.call(app:current(), nil, "union_probe", args) end
  t.eq("left", call({ label = "left", choice = 1, items = { id = 1 } }).label)
  assert(call({ label = naive.json.null, mode = naive.json.null, choice = "é界", items = { false } }).label == naive.json.null)
  local function reject(name, value)
    local ok, err = pcall(call, { [name] = value })
    assert(not ok and err:find("Invalid " .. name, 1, true), tostring(err))
  end
  reject("label", 1)
  reject("mode", "right")
  for _, value in ipairs({ 0, 4, 1.5, "a", "abcde", false }) do reject("choice", value) end
  reject("items", { 1 })
  reject("empty", "x")
  reject("malformed", false)
  t.eq(2, calls)
end)

local function boolean_probe(app)
  app:open("/one")
  naive.tools.register("boolean_probe", {
    description = "Check boolean schemas",
    input_schema = {
      type = "object", additionalProperties = false,
      properties = {
        any = { type = "array", items = true },
        empty = { type = "array", items = false },
        allowed = true, forbidden = false,
        open = { type = "object", additionalProperties = true },
      },
    },
    run = function(_, args) return args end,
  })
  return function(args) return naive.tools.call(app:current(), nil, "boolean_probe", args) end
end

t.it("accepts arbitrary array items when items is true", function(app)
  local call = boolean_probe(app)
  local values = { 1, false, "text", naive.json.null, { id = 1 } }
  t.eq(values, call({ any = values }).any)
end)

t.it("accepts only empty arrays when items is false", function(app)
  local call = boolean_probe(app)
  local empty = naive.json.decode("[]")
  t.eq(empty, call({ empty = empty }).empty)
  local ok, err = pcall(call, { empty = { false } })
  assert(not ok and err:find("Invalid empty", 1, true), tostring(err))
end)

t.it("distinguishes forbidden properties from unknown arguments", function(app)
  local call = boolean_probe(app)
  local args = { allowed = false, open = { extra = 1 } }
  t.eq(args, call(args))
  for key, reason in pairs({ forbidden = "Invalid forbidden", extra = "Unknown argument: extra" }) do
    local ok, err = pcall(call, { [key] = false })
    assert(not ok and err:find(reason, 1, true), tostring(err))
  end
end)
