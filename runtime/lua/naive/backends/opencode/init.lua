-- OpenCode shares MCP servers across sessions in a directory. Each turn
-- gets a private ACP process so its Naive bridge belongs only to that turn.
local acp = require("naive.backends.acp")
local worker = naive --[[@as Naive.Worker]]

-- OpenCode only mentions a move to another project, and only on the next prompt.
-- Ask after each turn, because the agent can also move within the project.
local function locate(state)
  if not state.started then return end
  local session
  worker.spawn({ "opencode", "api", "GET", "/api/session/" .. state.id, "--standalone" }, {
    cwd = os.getenv("HOME"),
    on_message = function(message) session = message.data end,
    on_exit = function()
      -- Older versions have no such request.
      local location = type(session) == "table" and session.location
      local directory = type(location) == "table" and location.directory
      if type(directory) == "string" and directory ~= state.directory then state.run:directory(directory) end
    end,
  }):close()
end

local function discover(publish)
  -- ACP reports choices only after opening a session. Let users choose the
  -- first model without creating an empty conversation in their account.
  local models = {}
  worker.spawn({ "opencode", "models", "--standalone" }, {
    cwd = os.getenv("HOME"),
    on_line = function(line)
      if line:match("^%S+/%S+$") then table.insert(models, { value = line, name = line }) end
    end,
    on_exit = function(exit)
      if exit.code ~= 0 or #models == 0 then return publish({}) end
      publish({
        { id = "model", name = "Model", type = "select", options = models },
        { id = "mode", name = "Mode", type = "select", options = {
          { value = "build", name = "Build" }, { value = "plan", name = "Plan" },
        } },
      })
    end,
  }):close()
end

return acp {
  name = "OpenCode",
  program = "opencode",
  full_detail = "Allow each request once when offered",
  reasoning = "effort",
  discover = discover,
  history = require("naive.backends.opencode.history"),
  locate = locate,
}
