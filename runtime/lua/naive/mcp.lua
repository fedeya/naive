---Named MCP servers that Naive hands to the agent of each session.
---@class Naive.Mcp
local M = {}
---@type {name: string, source: Naive.McpServer|fun(ctx: Naive.AgentContext): Naive.McpServer?}[]
local entries = {}
local fields = { command = true, args = true, env = true, url = true, headers = true }

---Copy only what an adapter may read. Empty lists stay out so they never
---reach a provider as the wrong JSON type.
---@param name string
---@param spec Naive.McpServer
---@return Naive.McpServer
local function check(name, spec)
  local function expect(ok, problem)
    if not ok then
      error(("MCP server %s · %s"):format(name, problem), 0)
    end
  end
  expect(type(spec) == "table", "expected a table with command or url")
  for key in pairs(spec) do
    expect(fields[key], "unknown field " .. tostring(key))
  end
  local function map(field)
    expect(spec[field] == nil or type(spec[field]) == "table", field .. " must map names to text")
    local values
    for key, value in pairs(spec[field] or {}) do
      expect(type(key) == "string" and key ~= "" and type(value) == "string", field .. " must map names to text")
      values = values or {}
      values[key] = value
    end
    return values
  end
  if spec.url ~= nil then
    expect(type(spec.url) == "string" and spec.url:match("^https?://%S+$"), "url must start with http:// or https://")
    expect(spec.command == nil and spec.args == nil and spec.env == nil, "set either url or command")
    return { url = spec.url, headers = map("headers") }
  end
  expect(type(spec.command) == "string" and spec.command ~= "", "set command or url")
  expect(spec.headers == nil, "headers need a url")
  expect(spec.args == nil or type(spec.args) == "table", "args must be a list of text")
  local args, count, last = nil, 0, 0
  for key, value in pairs(spec.args or {}) do
    expect(math.type(key) == "integer" and key >= 1 and type(value) == "string", "args must be a list of text")
    args = args or {}
    args[key], count, last = value, count + 1, math.max(last, key)
  end
  expect(count == last, "args must be a list of text")
  return { command = spec.command, args = args, env = map("env") }
end

---@param name string
---@param source Naive.McpServer|fun(ctx: Naive.AgentContext): Naive.McpServer?
function M.add(name, source)
  assert(
    type(name) == "string" and #name <= 64 and name:match("^[%w_-]+$"),
    "expected a server name of letters, digits, _ or -"
  )
  assert(name ~= "naive", "naive is the name of the built-in server")
  assert(not name:find("__", 1, true), "expected a server name without __, which separates it from its tools")
  assert(not name:find("^_") and not name:find("_$"), "expected a server name that does not start or end with _")
  assert(not name:find("^naive_"), "naive_ is the prefix of the built-in server")
  if type(source) ~= "function" then
    check(name, source)
  end
  for _, entry in ipairs(entries) do
    if entry.name == name then
      entry.source = source
      return
    end
  end
  entries[#entries + 1] = { name = name, source = source }
end

function M.remove(name)
  for i, entry in ipairs(entries) do
    if entry.name == name then
      return table.remove(entries, i)
    end
  end
end

function M.clear()
  entries = {}
end

function M.list()
  local names = {}
  for i, entry in ipairs(entries) do
    names[i] = entry.name
  end
  return names
end

---@param ctx Naive.AgentContext
---@return table<string, Naive.McpServer>? servers Nil when the session gets none.
function M.resolve(ctx)
  local servers
  for _, entry in ipairs(entries) do
    local spec = entry.source
    if type(spec) == "function" then
      spec = spec(ctx)
    end
    if spec then
      servers = servers or {}
      servers[entry.name] = check(entry.name, spec)
    end
  end
  return servers
end

---@param values? table<string, string>
---@return string? names Never the values, which can be credentials.
local function names(values)
  local list = {}
  for name in pairs(values or {}) do
    list[#list + 1] = name
  end
  table.sort(list)
  if #list > 0 then
    return table.concat(list, ", ")
  end
end

local function inspect(ctx)
  local servers, items = M.resolve(ctx) or {}, {}
  for _, name in ipairs(M.list()) do
    local spec = servers[name]
    if spec then
      local target = spec.url or table.concat({ spec.command, table.unpack(spec.args or {}) }, " ")
      local private = names(spec.url and spec.headers or spec.env)
      items[#items + 1] = {
        name = name,
        target = target,
        detail = target
          .. (private and ("\n\n%s · %s"):format(spec.url and "Headers" or "Environment", private) or ""),
      }
    end
  end
  return items
end

local function context(uuid)
  if type(uuid) == "string" then
    return naive.tools.inspect(naive.sessions.list({ uuid = uuid })[1])
  end
end

naive.on_daemon(function()
  naive.bridge.handle("mcp.inspect", function(uuid)
    local ctx = context(uuid)
    if not ctx then
      return nil, "Session closed"
    end
    local ok, items = pcall(inspect, ctx)
    if not ok then
      if type(items) == "string" and items:match("^MCP server [%w_-]+ · ") then
        return nil, items
      end
      return nil, "Could not resolve MCP servers"
    end
    return items
  end)
end)

function M.show()
  local session = naive.sessions.list({ active = true })[1]
  if not session then
    return naive.notify("Open a session first")
  end
  local items, reason = naive.bridge.call("mcp.inspect", session.uuid)
  if not items then
    return naive.notify(reason)
  end
  naive.ui.select(items, {
    header = "MCP servers for this session",
    empty = "No servers · add one with naive.mcp.add",
    action = "close",
    format_item = function(item)
      return item.name, item.target
    end,
    preview = function(item)
      return item.detail
    end,
  }, function() end)
end

return M
