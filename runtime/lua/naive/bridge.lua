return function(lent)
local tasks = require("naive.task")
local outside = require("naive.events").outside_render

---@class Naive.Bridge
---@field connected Naive.Observable<boolean>
local M = {}

---@class Naive.BridgeMessage
---@field type "event"|"request"|"reply"
---@field topic? string Of an event.
---@field method? string Of a request.
---@field id? integer|string Joins a reply to its request.
---@field payload? unknown
---@field bytes? table[] Binary strings in a reply.
---@field error? string Why a request failed.
---@field unhandled? boolean No handler was registered on this peer.

local combined = naive.role == "combined"
local connection_state = naive.state.atom(combined)
M.connected = connection_state
---@type table<string, function[]>, table<string, function>
local listeners, handlers = {}, {}
local daemon = naive.role == "daemon"
local peers = {}
local client = naive.role == "client"
local function scope(name, host)
  if host == true and client then return "*" .. name end
  if host and not daemon and host ~= true then return #host .. ":" .. host .. name end
  return ":" .. name
end
---@type table<integer, {done: function, targets?: table<string, boolean>}>
local waiting = {}
---@type (fun(message: Naive.BridgeMessage, peer?: unknown))?
local send
---@type Naive.BridgeMessage[]?
local queue = naive.role == "client" and {} or nil
local connection = 0
local requests = 0
---@type {load: fun(host?: string), clear: fun(host: string)}[]
local mirrors = {}

local array = getmetatable(naive.json.decode("[]"))

---Copy plain data and refuse what could not reach another process.
---@param value unknown
---@param parents table<table, true>
---@param bytes? table[]
---@param path? (string|integer)[]
local function copy(value, parents, bytes, path)
  local kind = type(value)
  if kind == "nil" or kind == "boolean" or value == naive.json.null then
    return value
  end
  if kind == "string" then
    if not bytes then
      assert(utf8.len(value), "bridge payloads take UTF-8 text")
    elseif not combined and (value:find("\0", 1, true) or not utf8.len(value)) then
      bytes[#bytes + 1] = { path = { table.unpack(path) }, data = value }
      return naive.json.null
    end
    return value
  end
  if kind == "number" then
    assert(value == value and math.abs(value) ~= math.huge, "bridge payloads take finite numbers")
    return value
  end
  assert(kind == "table", "bridge payloads take plain data, not a " .. kind)
  assert(not parents[value], "bridge payloads cannot contain themselves")
  parents[value] = true
  local marked = array ~= nil and getmetatable(value) == array
  local result, items, fields = marked and naive.json.decode("[]") or {}, 0, 0
  for key, item in pairs(value) do
    if math.type(key) == "integer" then
      items = items + 1
    else
      fields = fields + 1
    end
    assert(
      type(key) == "string" and utf8.len(key) or math.type(key) == "integer",
      "bridge payloads take text keys or a list"
    )
    if path then path[#path + 1] = key end
    result[key] = copy(item, parents, bytes, path)
    if path then path[#path] = nil end
  end
  assert(items == 0 or fields == 0 and items == #value, "bridge payloads take text keys or a list")
  parents[value] = nil
  return result
end

local function plain(value)
  return copy(value, {})
end

---@param value unknown
---@param what string
local function named(value, what)
  assert(type(value) == "string" and value ~= "", "expected " .. what)
end

---@param topic string
---@param payload unknown
---@param peer? string
local function deliver(topic, payload, peer)
  local heard = { table.unpack(listeners[scope(topic, peer)] or {}) }
  if client then
    for _, listener in ipairs(listeners[scope(topic, true)] or {}) do heard[#heard + 1] = listener end
  end
  for _, listener in ipairs(heard) do
    local ok, err = pcall(tasks._invoke, listener, plain(payload), peer)
    if not ok then
      naive.defer(0, function()
        error(err, 0)
      end, true)
    end
  end
end

---@param message Naive.BridgeMessage
---@param peer? unknown
---@return boolean
local function post(message, peer)
  if send then
    if not daemon and peer and not peers[peer] then return false end
    if daemon and (not next(peers) or peer and not peers[peer]) then
      return false
    end
    send(message, peer)
  elseif queue and not peer then
    queue[#queue + 1] = message
  else
    return false
  end
  return true
end

---@param method string
---@param payload unknown
---@return unknown result
---@return string? reason
---@return boolean? unhandled
---@return table[]? bytes
local function run(method, payload, peer)
  local handler = handlers[scope(method, peer)] or client and handlers[scope(method, true)]
  if not handler then
    return nil, "Nothing answers " .. method, true
  end
  local ok, result, reason = pcall(handler, payload, peer)
  local bytes = {}
  if ok then
    ok, result = pcall(copy, result, {}, bytes, {})
  end
  if not ok then
    return nil, tostring(result)
  end
  return result, result == nil and reason and tostring(reason) or nil, nil, #bytes > 0 and bytes or nil
end

---Tell the other side that something happened. A daemon tells every client, and
---nobody hears it while none is connected.
---@param topic string
---@param payload? unknown Text, numbers, booleans, and tables of them.
---@param opts? {host?: string} A mounted host, from a client.
function M.emit(topic, payload, opts)
  named(topic, "a topic")
  payload = plain(payload)
  if combined then
    return deliver(topic, payload)
  end
  post({ type = "event", topic = topic, payload = payload }, opts and opts.host)
end

---Listen to what the other side emits. Each call runs as an action.
---@param topic string
---@param fn fun(payload: any, peer?: string)
---@param opts? {host?: string|true} On a client, a mounted host, or true for the primary and every mounted one.
---@return fun() remove
function M.on(topic, fn, opts)
  named(topic, "a topic")
  assert(type(fn) == "function", "expected a listener")
  topic = scope(topic, opts and opts.host)
  local list = listeners[topic] or {}
  listeners[topic] = list
  local function entry(...)
    return fn(...)
  end
  list[#list + 1] = entry
  return function()
    for i, item in ipairs(list) do
      if item == entry then
        table.remove(list, i)
        if #list == 0 then listeners[topic] = nil end
        return
      end
    end
  end
end

---Answer the calls of the other side. The function can wait. Return a value, or
---nil and a reason. Result strings can contain arbitrary bytes, including inside tables.
---An error also reaches the caller as a reason.
---@param method string
---@param fn fun(payload: any, peer?: string): unknown, string?
---@param opts? {host?: string|true} On a client, a mounted host, or true for the primary and every mounted one.
---@return fun() remove
function M.handle(method, fn, opts)
  named(method, "a method")
  assert(type(fn) == "function", "expected a handler")
  method = scope(method, opts and opts.host)
  assert(not handlers[method], "already handled: " .. method)
  handlers[method] = fn
  return function()
    if handlers[method] == fn then
      handlers[method] = nil
    end
  end
end

---Ask the other side. Without a callback, wait for the reply in a suspendable
---action. In a single process the callback can run before `call` returns, and
---across a connection it runs later, so do not depend on the order. Several
---clients can be connected, and then the first handler to reply counts.
---@param method string
---@param payload? unknown
---@param done? fun(result: any, reason?: string)
---@param peer? string|{host?: string} Target a client from the daemon or a mounted host from a client.
---@return any result
---@return string? reason
function M.call(method, payload, done, peer)
  assert(peer == nil or daemon and type(peer) == "string" or not daemon and type(peer) == "table", "only the daemon targets a client")
  named(method, "a method")
  assert(done == nil or type(done) == "function", "expected a reply callback")
  payload = plain(payload)
  if combined then
    if not done then
      local result, reason = run(method, payload)
      return result, reason
    end
    tasks._invoke(function()
      local result, reason = run(method, payload)
      done(result, reason)
    end)
    return
  end
  if not done then
    return tasks.wait(function(resume)
      M.call(method, payload, resume, peer)
    end)
  end
  if not daemon then peer = peer and peer.host end
  requests = requests + 1
  local id = requests
  local targets
  if daemon then
    targets = {}
    for client in pairs(peers) do
      if not peer or client == peer then
        targets[client] = true
      end
    end
  end
  waiting[id] = { done = done, targets = targets, host = not daemon and peer or nil }
  if not post({ type = "request", id = id, method = method, payload = payload }, peer) then
    waiting[id] = nil
    done(nil, naive.role == "client" and "The connection was lost" or "No client is connected")
  end
end

---What identifies the current connection to a host.
---@param host? string
local function link(host)
  return host and peers[host] or connection
end

---A table that the daemon writes and every client reads, for state that a client
---draws. A client that connects later receives what is there. It also mirrors
---the table of each mounted host until that host disconnects.
---@generic V
---@param name string
---@param changed? fun(key: string|integer, value?: any, host?: string) Runs in the clients.
---@return {get: (fun(key: string|integer, host?: string): any), set: fun(key: string|integer, value?: any), dispose: fun()}
function M.shared(name, changed)
  ---@type table<string|false, table<string|integer, any>> The primary is false.
  local tables = { [false] = {} }
  local S = {}
  local observed = {}
  local function publish(key, value, host)
    local cells = observed[host or false]
    if cells and cells[key] then cells[key]:set(value) end
  end
  local remove, mirror, disposed
  function S.get(key, host)
    if key == nil then return end
    local values = tables[host or false]
    if not lent.state.tracking() then return values and values[key] end
    local cells = observed[host or false]
    if not cells then
      cells = setmetatable({}, { __mode = "v" })
      observed[host or false] = cells
    end
    local cell = cells[key] or naive.state.atom(values and values[key])
    cells[key] = cell
    return cell:get()
  end
  function S.set(key, value)
    outside("shared.set")
    assert(not disposed, "disposed " .. name)
    assert(not client, "only the daemon writes " .. name)
    assert(type(key) == "string" or math.type(key) == "integer", "expected a text or integer key")
    local values = tables[false]
    values[key] = plain(value)
    publish(key, values[key])
    if combined then
      if changed then
        changed(key, values[key])
      end
    else
      M.emit(name, { key = key, value = value })
    end
  end
  if daemon then
    remove = M.handle(name, function()
      local entries = {}
      for key, value in pairs(tables[false]) do
        entries[#entries + 1] = { key = key, value = value }
      end
      return entries
    end)
  elseif client then
    local function apply(entry, host, loading)
      tables[host or false] = tables[host or false] or {}
      tables[host or false][entry.key] = entry.value
      publish(entry.key, entry.value, host)
      if changed and not loading then
        changed(entry.key, entry.value, host)
      end
    end
    remove = M.on(name, apply, { host = true })
    mirror = {}
    function mirror.load(host)
      local current = link(host)
      M.call(name, nil, function(entries)
        if disposed or link(host) ~= current then
          return
        end
        local old = tables[host or false] or {}
        naive.state.batch(function()
          tables[host or false] = {}
          for _, entry in ipairs(entries or {}) do
            apply(entry, host, true)
          end
          for key in pairs(old) do
            if tables[host or false][key] == nil then
              publish(key, nil, host)
            end
          end
        end)
        if changed then
          for _, entry in ipairs(entries or {}) do changed(entry.key, entry.value, host) end
          for key in pairs(old) do
            if S.get(key, host) == nil then changed(key, nil, host) end
          end
        end
      end, { host = host })
    end
    function mirror.clear(host)
      local old = tables[host]
      tables[host] = nil
      if old then
        naive.state.batch(function()
          for key in pairs(old) do publish(key, nil, host) end
        end)
      end
      if not old or not changed then
        return
      end
      naive.defer(0, function()
        for key in pairs(old) do
          if not disposed and S.get(key, host) == nil then
            changed(key, nil, host)
          end
        end
      end, true)
    end
    mirrors[#mirrors + 1] = mirror
    if send then
      mirror.load()
      for host in pairs(peers) do
        mirror.load(host)
      end
    end
  end
  function S.dispose()
    if disposed then return end
    outside("shared.dispose")
    disposed = true
    if remove then remove() end
    for i, other in ipairs(mirrors) do
      if other == mirror then
        table.remove(mirrors, i)
        break
      end
    end
    local old = tables[false]
    tables = { [false] = {} }
    naive.state.batch(function()
      for _, cells in pairs(observed) do
        for _, cell in pairs(cells) do cell:set(nil) end
      end
    end)
    if daemon then
      for key in pairs(old) do
        M.emit(name, { key = key })
      end
    elseif combined and changed then
      for key in pairs(old) do
        changed(key)
      end
    end
  end
  return S
end

---Fail the calls that a connection leaves without an answer.
local function abandon(peer)
  for id, call in pairs(waiting) do
    if peer and daemon then call.targets[peer] = nil end
    if not peer or daemon and not next(call.targets) or call.host == peer then
      waiting[id] = nil
      naive.defer(0, function()
        call.done(nil, "The connection was lost")
      end, true)
    end
  end
end

function M.remote(peer)
  return peer ~= nil and (not peers[peer] or peers[peer].remote) or false
end

local function host_changed(host, connected)
  assert(not daemon)
  peers[host] = connected and {remote=true} or nil
  if not connected then abandon(host) end
  for _, mirror in ipairs(mirrors) do
    if connected then mirror.load(host) else mirror.clear(host) end
  end
end

local function peer_changed(peer, connected, remote)
  assert(daemon and send, "expected an attached daemon")
  if connected then
    assert(not peers[peer], "already connected")
    peers[peer] = {remote=remote==true}
  else
    peers[peer] = nil
    abandon(peer)
  end
end

local function peer_focus(peer, uuid)
  assert(peers[peer], "unknown client").focus = uuid
end

---Whether any connected client focuses this session or it is active locally in combined mode.
---@param uuid string
function M.focused(uuid)
  if not uuid then return false end
  if combined then
    local session = naive.sessions.list({ uuid = uuid })[1]
    return session ~= nil and session.active == true
  end
  for _, client in pairs(peers) do
    if client.focus == uuid then return true end
  end
  return false
end

---The host connects the other side here. `send` receives each message and, for a
---reply, the peer that asked. Call the returned function with each message that
---arrives and who sent it. Without `send`, the connection is over. A new one
---replaces it, and what arrives from an earlier one is ignored.
---@param to? fun(message: Naive.BridgeMessage, peer?: unknown)
---@return fun(message: Naive.BridgeMessage, peer?: unknown)?
local function attach(to)
  assert(not combined, "a single process needs no connection")
  if send or not to then
    abandon()
    local hosts = client and peers or {}
    peers = {}
    for host in pairs(hosts) do
      for _, mirror in ipairs(mirrors) do mirror.clear(host) end
    end
    if send and not daemon then
      connection_state:set(false)
    end
  end
  local pending = queue or {}
  send, queue = to, nil
  connection = connection + 1
  connection_state:set(to ~= nil)
  if not to then
    return
  end
  local current = connection
  for _, mirror in ipairs(mirrors) do
    mirror.load()
  end
  for _, message in ipairs(pending) do
    to(message)
  end
  return function(message, peer, host)
    if current ~= connection then return end
    if not daemon then peer = host end
    local client = peer and assert(peers[peer], "unknown peer")
    local function live()
      return current == connection and (not peer or peers[peer] == client)
    end
    naive.defer(0, function()
      if not live() then
        return
      end
      if message.type == "event" then
        deliver(message.topic, message.payload, peer)
      elseif message.type == "request" then
        local result, reason, unhandled, bytes = run(message.method, message.payload, peer)
        if live() then
          post({ type = "reply", id = message.id, payload = result, bytes = bytes, error = reason, unhandled = unhandled }, peer)
        end
      else
        local call = waiting[message.id]
        if call and (daemon and call.targets[peer] or not daemon and call.host == peer) then
          if daemon and message.unhandled then
            call.targets[peer] = nil
            if next(call.targets) then return end
          end
          waiting[message.id] = nil
          call.done(message.payload, message.error)
        end
      end
    end, true)
  end
end

lent.bridge = {
  attach = attach,
  peer = peer_changed,
  focus = peer_focus,
  host = host_changed,
}

return M
end
