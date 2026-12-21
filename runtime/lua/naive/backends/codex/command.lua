-- A pipeline can describe multiple actions. Only label unambiguous commands.
---@param item Naive.CodexItem
---@return string
local function title(item)
  local actions = item.commandActions
  local action = type(actions) == "table" and #actions == 1 and actions[1]
  if type(action) == "table" then
    if action.type == "read" and type(action.name) == "string" then
      return "Read    " .. action.name
    elseif action.type == "search" and type(action.query) == "string" then
      local where = type(action.path) == "string" and (" in " .. action.path) or ""
      return "Search  " .. action.query .. where
    elseif action.type == "listFiles" then
      return "List    " .. (type(action.path) == "string" and action.path or ".")
    end
  end
  return "Shell   " .. (type(item.command) == "string" and item.command or "Command")
end

---@type table<string, Naive.ItemStatus>
local statuses = {
  inProgress = "running", completed = "completed", failed = "failed", declined = "declined",
}

---@param item Naive.CodexItem
---@return Naive.ItemSnapshot?
return function(item)
  if type(item.id) ~= "string" or not item.id:find("%S") then return nil end
  local status = statuses[item.status]
  if not status then return nil end
  return {
    id = item.id, kind = "command", status = status, title = title(item),
    text = type(item.aggregatedOutput) == "string" and item.aggregatedOutput or nil,
    data = {
      command = item.command, cwd = item.cwd, actions = item.commandActions,
      exit_code = item.exitCode, duration_ms = item.durationMs,
    },
  }
end
