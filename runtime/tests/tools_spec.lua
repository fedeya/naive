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
