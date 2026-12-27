---Named MCP servers that Naive hands to the agent of each session.
---@class Naive.Mcp
local M = {}
---@type {name: string, source: Naive.McpServer|fun(ctx: Naive.AgentContext): Naive.McpServer?}[]
local entries = {}
local fields = { command = true, args = true, env = true, url = true, headers = true, relay = true }

---What a relay passes to carry MCP over streamable HTTP. Change it before
---the first conversation to let another header through.
---@type {methods: string[], forward: string[], claim: string[], max_bytes: integer, timeout: integer}
M.transport = {
  methods = { "GET", "POST", "DELETE" },
  forward = { "accept", "content-type", "last-event-id", "mcp-*" },
  claim = { "mcp-session-id" },
  max_bytes = 8 * 1024 * 1024,
  timeout = 60 * 60 * 1000,
}

---@class Naive.McpRoute
---@field url string The address of the server that it was opened for.
---@field relay Naive.Relay
---@field last? Naive.McpStatus

---@type table<integer, table<string, Naive.McpRoute>>
local routes = {}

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
    expect(spec.relay == nil or type(spec.relay) == "boolean", "relay must be true or false")
    local headers, relay = map("headers"), spec.relay
    if relay == nil then
      relay = headers ~= nil
    end
    return { url = spec.url, headers = headers, relay = relay or nil }
  end
  expect(type(spec.command) == "string" and spec.command ~= "", "set command or url")
  expect(spec.headers == nil, "headers need a url")
  expect(spec.relay == nil, "relay needs a url")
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

---Read every server as it is registered now. A function can add and remove
---servers, which counts from the next call on.
---@param ctx Naive.AgentContext
---@return string[] names In the order of the list, also of the ones without a server.
---@return table<string, Naive.McpServer> servers
---@return table<string, true> failed
---@return any problem The first one.
local function read(ctx)
  local snapshot, names, servers, failed, problem = {}, {}, {}, {}, nil
  for i, entry in ipairs(entries) do
    snapshot[i], names[i] = { name = entry.name, source = entry.source }, entry.name
  end
  for _, entry in ipairs(snapshot) do
    local ok, spec = pcall(function()
      local spec = entry.source
      if type(spec) == "function" then
        spec = spec(ctx)
      end
      return spec and check(entry.name, spec) or nil
    end)
    if ok then
      servers[entry.name] = spec
    else
      failed[entry.name] = true
      problem = problem or spec or "unknown error"
    end
  end
  return names, servers, failed, problem
end

---The servers of a session as you wrote them. `relay` is true for the ones
---that go through Naive. This opens nothing, so inspectors can call it.
---@param ctx Naive.AgentContext
---@return table<string, Naive.McpServer>? servers Nil when the session gets none.
function M.resolve(ctx)
  local _, servers, _, problem = read(ctx)
  if problem then
    error(problem, 0)
  end
  return next(servers) and servers or nil
end

---What one answer says about a server. Replace it to word or weigh answers
---differently.
---@param result Naive.RelayResult
---@return boolean? ok, string? problem, string? hint Nothing for an answer that says nothing.
function M.judge(result)
  local status = result.status
  if not status then
    local error = result.error or "unknown error"
    return false, "not reachable", error:match(".* · (.*)$") or error
  end
  if status < 300 or status == 304 then
    return true
  end
  if status == 401 or status == 403 then
    return false, ("credentials refused (%d)"):format(status), "check its headers"
  end
  if status < 400 then
    return false, ("redirected (%d)"):format(status), "check its url"
  end
  if status >= 500 then
    return false, ("server failed (%d)"):format(status)
  end
  if result.method ~= "POST" then
    return nil
  end
  if status == 404 then
    return false, "not found (404)", "check its url"
  end
  return false, ("request refused (%d)"):format(status)
end

---@param spec Naive.McpServer
---@param ctx Naive.AgentContext
---@return Naive.RelayOptions
local function request(spec, ctx)
  local options = { url = spec.url, headers = spec.headers, session = ctx.session }
  for key, value in pairs(M.transport) do
    options[key] = value
  end
  return options
end

---@param name string
---@param spec Naive.McpServer
---@param ctx Naive.AgentContext
---@return Naive.McpRoute
local function connect(name, spec, ctx)
  ---@type Naive.McpRoute
  local route = { url = spec.url }
  local options = request(spec, ctx)
  options.on_result = function(result)
    if result.cancelled then
      return
    end
    if result.missed then
      route.last = nil
    end
    local ok, problem, hint = M.judge(result)
    if ok ~= nil then
      route.last = { ok = ok, problem = problem, hint = hint, at = os.time() }
    end
  end
  options.on_close = function()
    local open = routes[ctx.session]
    if open and open[name] == route then
      open[name] = nil
    end
    if open and not next(open) then
      routes[ctx.session] = nil
    end
  end
  local relay, reason = naive.net.relay(options)
  if not relay then
    error(("MCP server %s · could not open its relay · %s"):format(name, reason), 0)
  end
  route.relay = relay
  return route
end

---@param session integer
---@param name string
local function close(session, name)
  local open = routes[session]
  local route = open[name]
  open[name] = nil
  if not next(open) then
    routes[session] = nil
  end
  route.relay:close()
end

---A server that cannot be read now was not removed. Another address is another
---server, which has to receive neither the token nor the MCP sessions.
---@param session integer
---@param servers table<string, Naive.McpServer>
---@param failed table<string, true>
local function close_removed(session, servers, failed)
  for name, route in pairs(routes[session] or {}) do
    local spec = servers[name]
    if not failed[name] and not (spec and spec.relay and spec.url == route.url) then
      close(session, name)
    end
  end
end

---Close the relays that a session no longer uses and open none. For a turn
---that cannot start, so that a removed server does not stay reachable.
---@param ctx Naive.AgentContext
function M.prune(ctx)
  local _, servers, failed = read(ctx)
  close_removed(ctx.session, servers, failed)
end

---What the provider of a session receives. A relayed server keeps its name
---and points at Naive, which holds the real address and headers. The local
---address and its credential stay the same until the session loses the server
---or the server gets another `url`.
---@param ctx Naive.AgentContext
---@return table<string, Naive.McpServer>? servers
function M.prepare(ctx)
  local names, servers, failed, problem = read(ctx)
  local session, opened = ctx.session, {}
  close_removed(session, servers, failed)
  if problem then
    error(problem, 0)
  end
  ---@param name string
  ---@param spec Naive.McpServer
  ---@return Naive.McpServer
  local function entry(name, spec)
    local route = (routes[session] or {})[name]
    if not route or not route.relay:set(request(spec, ctx)) then
      local fresh = connect(name, spec, ctx)
      if route then
        close(session, name)
      end
      route = fresh
      routes[session] = routes[session] or {}
      routes[session][name] = route
      opened[#opened + 1] = name
    end
    return { url = route.relay.url, headers = { Authorization = "Bearer " .. route.relay.token } }
  end
  local result = {}
  local ok, reason = pcall(function()
    for _, name in ipairs(names) do
      local spec = servers[name]
      if spec and spec.relay then
        result[name] = entry(name, spec)
      else
        result[name] = spec
      end
    end
  end)
  if not ok then
    for _, name in ipairs(opened) do
      close(session, name)
    end
    error(reason, 0)
  end
  return next(result) and result or nil
end

---What the relayed servers of a session last answered, by name. A server is
---absent until its session starts a conversation with it.
---@param session integer
---@return table<string, Naive.McpStatus>
function M.status(session)
  local status = {}
  for name, route in pairs(routes[session] or {}) do
    status[name] = route.last or {}
  end
  return status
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
  local order, servers, _, wrong = read(ctx)
  if wrong then
    error(wrong, 0)
  end
  local status, open, items = M.status(ctx.session), routes[ctx.session] or {}, {}
  for _, name in ipairs(order) do
    local spec = servers[name]
    if spec then
      local target = spec.url or table.concat({ spec.command, table.unpack(spec.args or {}) }, " ")
      local private = names(spec.url and spec.headers or spec.env)
      items[#items + 1] = {
        name = name,
        target = target,
        http = spec.url ~= nil,
        private = private,
        relay = spec.relay,
        last = open[name] and open[name].url == spec.url and status[name] or nil,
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

---@param seconds integer
local function ago(seconds)
  if seconds < 60 then
    return "just now"
  end
  if seconds < 3600 then
    return ("%d min ago"):format(seconds // 60)
  end
  return ("%d h ago"):format(seconds // 3600)
end

function M.show()
  local session = naive.sessions.list({ active = true })[1]
  if not session then
    return naive.notify("Open a session first")
  end
  local items, reason = naive.bridge.call("mcp.inspect", session.uuid)
  if not items then
    return naive.notify(reason)
  end
  local icons = require("naive.conversation").icons
  for _, item in ipairs(items) do
    local private = item.private
    local detail = { item.target, "" }
    if private then
      detail[#detail + 1] = ("%s · %s"):format(item.http and "Headers" or "Environment", private)
    end
    if item.relay then
      local last = item.last
      detail[#detail + 1] = "Through Naive · the agent gets a local address and Naive adds the headers"
      if not last then
        item.state = "not used yet"
        detail[#detail + 1] = "Not used yet · this session has to start a conversation first"
      elseif last.ok == nil then
        item.state = "no answer yet"
        detail[#detail + 1] = "No answer yet · Naive has not seen one that says how it is"
      elseif last.ok then
        item.state, item.icon = "reachable", icons.done
        detail[#detail + 1] = "Reachable · answered " .. ago(os.time() - last.at)
      else
        item.state, item.icon = last.problem, icons.error
        local problem = last.problem:gsub("^%l", string.upper) .. (last.hint and " · " .. last.hint or "")
        detail[#detail + 1] = ("%s · %s"):format(problem, ago(os.time() - last.at))
      end
    elseif item.http then
      detail[#detail + 1] = private and "Direct · the agent receives the headers"
        or "Direct · the agent connects by itself"
    end
    item.detail = table.concat(detail, "\n")
  end
  naive.ui.select(items, {
    header = "MCP servers for this session",
    empty = "No servers · add one with naive.mcp.add",
    action = "close",
    format_item = function(item)
      return item.name, (item.state and item.state .. " · " or "") .. item.target, item.icon
    end,
    preview = function(item)
      return item.detail
    end,
  }, function() end)
end

return M
