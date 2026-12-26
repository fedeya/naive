local acp = require("naive.backends.acp")
local worker = naive --[[@as Naive.Worker]]

local function locate(state)
  if not state.started then return end
  local session
  worker.spawn({ "opencode", "api", "GET", "/api/session/" .. state.id, "--standalone" }, {
    cwd = os.getenv("HOME"),
    on_message = function(message) session = message.data end,
    on_exit = function()
      local location = type(session) == "table" and session.location
      local directory = type(location) == "table" and location.directory
      if type(directory) == "string" and directory ~= state.directory then state.run:directory(directory) end
    end,
  }):close()
end

local function discover(publish)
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
  servers = function(integration) return integration and integration.servers end,
  history = require("naive.backends.opencode.history"),
  locate = locate,
}
