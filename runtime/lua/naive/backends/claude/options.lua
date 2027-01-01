local common = require("naive.backends.options")
local worker = naive --[[@as Naive.Worker]]
local M = {}

---@class Naive.ClaudePermission
---@field id string
---@field mode string The CLI's own name.
---@field detail string
---@field disallowed? string

---@type Naive.ClaudePermission[]
local permissions = {
  {
    id = "read-only", mode = "dontAsk",
    detail = "Reads files and safe commands without asking",
    disallowed = "Edit,Write,NotebookEdit",
  },
  { id = "default", mode = "manual", detail = "Asks before edits and commands" },
  { id = "workspace", mode = "acceptEdits", detail = "Edits files, asks for other commands" },
  { id = "plan", mode = "plan", detail = "Proposes a plan before changing anything" },
  { id = "auto", mode = "auto", detail = "Claude Code checks each action by itself" },
  { id = "full", mode = "bypassPermissions", detail = "No questions" },
}
M.default_permission = "default"

---@param value unknown
---@return unknown
function M.mode(value)
  return value == "default" and "manual" or value
end

local by_id = common.index(permissions)

local str = common.str

---@param configured unknown The mode from the user's settings.
---@return Naive.OptionSpec
local function permission_spec(configured)
  local mode, default = M.mode(configured), M.default_permission
  for _, permission in ipairs(permissions) do
    if permission.mode == mode then default = permission.id end
  end
  return common.permissions(permissions, default)
end

---@param levels unknown
---@param wanted? string
---@return Naive.OptionSpec[]?
local function reasoning(levels, wanted)
  if not worker.json.is_array(levels) or #levels == 0 then return nil end
  ---@type Naive.OptionChoice[]
  local choices = {
    { id = "default", label = "Default effort", detail = "Claude Code decides" },
  }
  for _, level in ipairs(levels --[=[@as string[]]=]) do
    choices[#choices + 1] = { id = level }
  end
  return common.reasoning(choices, wanted, "default")
end

---@param reply table
---@param settings table
---@return Naive.OptionSpec[]
local function specs(reply, settings)
  local effective = type(settings.effective) == "table" and settings.effective or {}
  local applied = type(settings.applied) == "table" and settings.applied or {}
  local configured = str(effective.effortLevel)
  ---@type Naive.OptionChoice[], string?, string?
  local models, wanted, current = {}, str(effective.model), nil
  local listed = false
  for _, model in ipairs(worker.json.is_array(reply.models) and reply.models or {}) do
    local id = str(model.value)
    if id and id ~= "default" then
      local running = model.resolvedModel == applied.model
      if running and not current then current = id end
      if id == wanted then listed = true end
      models[#models + 1] = {
        id = id, label = str(model.displayName), detail = str(model.description),
        options = reasoning(model.supportedEffortLevels, configured or running and str(applied.effort) or nil),
      }
    end
  end
  if wanted and wanted ~= "default" and not listed then
    table.insert(models, 1, { id = wanted, detail = "From your Claude Code settings" })
    listed = true
  end
  return common.models(models, listed and wanted or current, permission_spec(reply.current_permission_mode))
end

---Read the models and the user's settings. This starts no conversation and uses no tokens.
---@param program string
---@param publish fun(options: Naive.OptionSpec[])
function M.describe(program, publish)
  ---@type table<string, table>
  local replies = {}
  local done = false
  local process = worker.spawn({
    program, "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
    "--no-session-persistence", "--strict-mcp-config", "--setting-sources", "user",
    "--settings", '{"disableAllHooks":true}',
  }, {
    cwd = os.getenv("HOME"),
    on_message = function(message)
      if message.type ~= "control_response" or type(message.response) ~= "table" then return end
      local response = message.response
      replies[response.request_id] = type(response.response) == "table" and response.response or {}
    end,
    on_exit = function()
      if done then return end
      done = true
      publish(specs(replies.models or {}, replies.settings or {}))
    end,
  })
  process:send({ type = "control_request", request_id = "models", request = { subtype = "initialize" } })
  process:send({ type = "control_request", request_id = "settings", request = { subtype = "get_settings" } })
  process:close()
end

---Whether every option can be applied. Never start with other permissions than requested.
---@param options table<string, string>
---@return string? problem
function M.problem(options)
  return common.problem(by_id, options.permissions, "Unknown Claude Code permissions · ")
end

---@class Naive.ClaudeLaunch
---@field args string[]
---@field key string A running process with another key cannot take the turn.
---@field suggest boolean Whether this process generates prompt suggestions.
---@field mode string The permission mode of the CLI.

---@param options table<string, string>
---@param suggest boolean
---@return Naive.ClaudeLaunch
function M.launch(options, suggest)
  local permission = assert(by_id[options.permissions or M.default_permission])
  local mode = permission.mode
  local args = { "--permission-mode", mode }
  if permission.disallowed then
    table.move({ "--disallowedTools", permission.disallowed }, 1, 2, #args + 1, args)
  end
  local effort = options.reasoning ~= "default" and options.reasoning or nil
  if options.model then table.move({ "--model", options.model }, 1, 2, #args + 1, args) end
  if effort then table.move({ "--effort", effort }, 1, 2, #args + 1, args) end
  if suggest then table.move({ "--prompt-suggestions", "true" }, 1, 2, #args + 1, args) end
  local full = mode == "bypassPermissions" and "full" or ""
  return {
    args = args, mode = mode, suggest = suggest,
    key = table.concat({
      options.model or "", effort or "", full, permission.disallowed or "", tostring(suggest),
    }, "\n"),
  }
end

return M
