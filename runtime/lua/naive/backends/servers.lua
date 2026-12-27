local M = {}

---@param values? table<string, any>
---@return fun(): string?, any
function M.ordered(values)
  local names = {}
  for name in pairs(values or {}) do
    names[#names + 1] = name
  end
  table.sort(names)
  local i = 0
  return function()
    i = i + 1
    if names[i] then
      return names[i], values[names[i]]
    end
  end
end

local function same(a, b)
  if a == b then
    return true
  end
  if type(a) ~= "table" or type(b) ~= "table" then
    return false
  end
  for key, value in pairs(a) do
    if not same(value, b[key]) then
      return false
    end
  end
  for key in pairs(b) do
    if a[key] == nil then
      return false
    end
  end
  return true
end

---Only revisioned entries opt into reconnecting a running conversation.
---A changed launch configuration requires resuming with the new settings.
---@param before? table<string, Naive.McpServer>
---@param after? table<string, Naive.McpServer>
---@return string[] reconnect, boolean restart
function M.changes(before, after)
  before, after = before or {}, after or {}
  local reconnect = {}
  for name, old in pairs(before) do
    if old.revision and not after[name] then
      return {}, true
    end
  end
  for name, spec in M.ordered(after) do
    local old = before[name]
    if spec.revision or old and old.revision then
      if
        not old
        or old.url ~= spec.url
        or old.command ~= spec.command
        or not same(old.headers, spec.headers)
        or not same(old.env, spec.env)
        or not same(old.args, spec.args)
      then
        return {}, true
      end
      if old.revision ~= spec.revision then
        reconnect[#reconnect + 1] = name
      end
    end
  end
  return reconnect, false
end

---Tell the relay owner that the provider is starting a new connection.
---Only entries with a revision need connection tracking.
function M.connecting(run, entries)
  for name, spec in M.ordered(entries) do
    if spec.revision then
      run:signal { kind = "mcp_connect", name = name }
    end
  end
end

return M
