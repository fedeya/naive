-- Session options offered by Claude Code, and how they map to its flags.
local worker = naive --[[@as Naive.Worker]]
local M = {}

-- The IDs are the CLI's own permission modes.
---@type Naive.OptionChoice[]
local permissions = {
  { id = "manual", label = "Ask", detail = "Asks before edits and commands" },
  { id = "acceptEdits", label = "Edit project", detail = "Edits files, asks for other commands" },
  { id = "plan", label = "Plan", detail = "Proposes a plan before changing anything" },
  { id = "auto", label = "Auto", detail = "Claude Code checks each action by itself" },
  { id = "bypassPermissions", label = "Full access", detail = "No questions" },
}

---@param value unknown
---@return string?
local function mode(value)
  -- The protocol still uses the original name of this mode.
  if value == "default" then value = "manual" end
  for _, choice in ipairs(permissions) do
    if choice.id == value then return choice.id end
  end
end
M.mode = mode

---@param value unknown
---@return string?
local function str(value)
  return type(value) == "string" and value ~= "" and value or nil
end

---@param default? string
---@return Naive.OptionSpec
local function permission_spec(default)
  return { id = "permissions", name = "Permissions", default = default or "manual", choices = permissions }
end

---@param levels unknown
---@param wanted? string
---@return Naive.OptionSpec[]?
local function reasoning(levels, wanted)
  if not worker.json.is_array(levels) or #levels == 0 then return nil end
  ---@type Naive.OptionChoice[], string
  local choices, default = {
    { id = "default", label = "Default effort", detail = "Claude Code decides" },
  }, "default"
  for _, level in ipairs(levels --[=[@as string[]]=]) do
    choices[#choices + 1] = { id = level }
    if level == wanted then default = level end
  end
  return { { id = "reasoning", name = "Reasoning", default = default, choices = choices } }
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
    -- Its "default" entry does not always run the model that it names.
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
  local permission = permission_spec(mode(reply.current_permission_mode))
  if #models == 0 then return { permission } end
  return {
    { id = "model", name = "Model", default = listed and wanted or current, choices = models }, permission,
  }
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
  -- It answers what it has already read before exiting.
  process:close()
end

---Whether every option can be applied. Never start with other permissions than requested.
---@param options table<string, string>
---@return string? problem
function M.problem(options)
  if options.permissions and not mode(options.permissions) then
    return "Unknown Claude Code permissions · " .. options.permissions
  end
end

---@class Naive.ClaudeLaunch
---@field args string[]
---@field key string A running process with another key cannot take the turn.
---@field mode string

---@param options table<string, string>
---@return Naive.ClaudeLaunch
function M.launch(options)
  local permission = mode(options.permissions) or "manual"
  local args = { "--permission-mode", permission }
  local effort = options.reasoning ~= "default" and options.reasoning or nil
  if options.model then table.move({ "--model", options.model }, 1, 2, #args + 1, args) end
  if effort then table.move({ "--effort", effort }, 1, 2, #args + 1, args) end
  local full = permission == "bypassPermissions" and "full" or ""
  return {
    args = args, mode = permission,
    key = table.concat({ options.model or "", effort or "", full }, "\n"),
  }
end

return M
