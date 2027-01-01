local worker = naive --[[@as Naive.Worker]]
local M = {}

---@class Naive.ClaudePermission
---@field id string
---@field mode string The CLI's own name.
---@field label string
---@field detail string
---@field disallowed? string

---@type Naive.ClaudePermission[]
local permissions = {
  {
    id = "read-only", mode = "dontAsk", label = "Read only",
    detail = "Reads files and safe commands without asking",
    disallowed = "Edit,Write,NotebookEdit",
  },
  { id = "default", mode = "manual", label = "Agent rules", detail = "Asks before edits and commands" },
  { id = "workspace", mode = "acceptEdits", label = "Edit project", detail = "Edits files, asks for other commands" },
  { id = "plan", mode = "plan", label = "Plan", detail = "Proposes a plan before changing anything" },
  { id = "auto", mode = "auto", label = "Auto", detail = "Claude Code checks each action by itself" },
  { id = "full", mode = "bypassPermissions", label = "Full access", detail = "No questions" },
}
M.default_permission = "default"

---@param value unknown
---@return unknown
function M.mode(value)
  return value == "default" and "manual" or value
end

---@param key "id"|"mode"
---@param value unknown
---@return Naive.ClaudePermission?
local function find(key, value)
  for _, permission in ipairs(permissions) do
    if permission[key] == value then return permission end
  end
end

---@param value unknown
---@return string?
local function str(value)
  return type(value) == "string" and value ~= "" and value or nil
end

---@param configured unknown The mode from the user's settings.
---@return Naive.OptionSpec
local function permission_spec(configured)
  local default = find("mode", M.mode(configured))
  ---@type Naive.OptionChoice[]
  local choices = {}
  for _, permission in ipairs(permissions) do
    choices[#choices + 1] = { id = permission.id, label = permission.label, detail = permission.detail }
  end
  return {
    id = "permissions", name = "Permissions",
    default = default and default.id or M.default_permission, choices = choices,
  }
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
  local permission = permission_spec(reply.current_permission_mode)
  if #models == 0 then return { permission } end
  return {
    { id = "model", name = "Model", default = listed and wanted or current, choices = models }, permission,
  }
end

---@param reply table
---@return {name: string, desc?: string, hint?: string}[]
local function slash_commands(reply)
  local list = {}
  for _, cmd in ipairs(worker.json.is_array(reply.commands) and reply.commands or {}) do
    local name = type(cmd) == "table" and str(cmd.name)
    if name then
      local entry = { name = name }
      local desc = str(cmd.description)
      local hint = str(cmd.argumentHint)
      if desc then entry.desc = desc end
      if hint then entry.hint = hint end
      list[#list + 1] = entry
    end
  end
  return list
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
      local commands = slash_commands(replies.models or {})
      if #commands > 0 then worker.signal { kind = "slash_commands", commands = commands } end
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
  if options.permissions and not find("id", options.permissions) then
    return "Unknown Claude Code permissions · " .. options.permissions
  end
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
  local permission = assert(find("id", options.permissions or M.default_permission))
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
