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

t.it("serializes MCP annotations and meta and rejects invalid fields at registration", function(app)
  app:open("/one")
  naive.tools.register("annotated_probe", {
    description = "Inspect state",
    annotations = { title = "Probe", read_only = true, destructive = false, idempotent = true, open_world = false },
    meta = { ["anthropic/alwaysLoad"] = true },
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
  t.eq({ ["anthropic/alwaysLoad"] = true }, probe._meta)
  t.eq(true, read_session.annotations.readOnlyHint)
  t.eq(false, read_session.annotations.destructiveHint)
  assert(not pcall(naive.tools.register, "bad_ann", {
    description = "Bad", annotations = { unknown_flag = true }, run = function() end,
  }))
  assert(not pcall(naive.tools.register, "bad_ann_type", {
    description = "Bad", annotations = { read_only = "yes" }, run = function() end,
  }))
  assert(not pcall(naive.tools.register, "bad_meta", {
    description = "Bad", meta = { [1] = true }, run = function() end,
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
