-- Messages between the halves of a plugin, one in the daemon and one in each
-- client. A single process delivers them at once. Otherwise the host connects
-- both sides, and replies arrive later. Payloads are plain data either way, so a
-- plugin that works in one process also works across a connection.
local tasks = require("naive.task")

---@class Naive.Bridge
local M = {}

---@class Naive.BridgeMessage
---@field type "event"|"request"|"reply"
---@field topic? string Of an event.
---@field method? string Of a request.
---@field id? integer Joins a reply to its request.
---@field payload? unknown
---@field error? string Why a request failed.

local combined = naive.role == "combined"
---@type table<string, function[]>, table<string, function>
local listeners, handlers = {}, {}
---@type table<integer, fun(result: unknown, reason?: string)>
local waiting = {}
---@type (fun(message: Naive.BridgeMessage, peer?: unknown))?
local send
-- What a client sends before its first connection. Without a queue, a message
-- that has no connection fails or gets lost.
---@type Naive.BridgeMessage[]?
local queue = naive.role == "client" and {} or nil
-- Changes with each connection, so that an earlier one cannot do anything.
local connection = 0
local requests = 0
-- What a client asks for again whenever it connects.
---@type fun()[]
local mirrors = {}

-- What JSON marks as an array stays one, even when it is empty. The mark is
-- protected, so getmetatable only tells that it is there.
local array = getmetatable(naive.json.decode("[]"))

---Copy plain data and refuse what could not reach another process.
---@param value unknown
---@param parents table<table, true>
local function copy(value, parents)
  local kind = type(value)
  if kind == "nil" or kind == "boolean" or value == naive.json.null then
    return value
  end
  if kind == "string" then
    assert(utf8.len(value), "bridge payloads take UTF-8 text")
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
    result[key] = copy(item, parents)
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
local function deliver(topic, payload)
  for _, listener in ipairs { table.unpack(listeners[topic] or {}) } do
    -- Each listener can wait, and one that fails does not stop the others.
    local ok, err = pcall(tasks._invoke, listener, plain(payload))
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
    send(message, peer)
  elseif queue then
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
local function run(method, payload)
  local handler = handlers[method]
  if not handler then
    return nil, "Nothing answers " .. method
  end
  local ok, result, reason = pcall(handler, payload)
  if ok then
    ok, result = pcall(plain, result)
  end
  if not ok then
    return nil, tostring(result)
  end
  return result, result == nil and reason and tostring(reason) or nil
end

---Tell the other side that something happened. A daemon tells every client, and
---nobody hears it while none is connected.
---@param topic string
---@param payload? unknown Text, numbers, booleans, and tables of them.
function M.emit(topic, payload)
  named(topic, "a topic")
  payload = plain(payload)
  if combined then
    return deliver(topic, payload)
  end
  post { type = "event", topic = topic, payload = payload }
end

---Listen to what the other side emits. Each call runs as an action.
---@param topic string
---@param fn fun(payload: any)
---@return fun() remove
function M.on(topic, fn)
  named(topic, "a topic")
  assert(type(fn) == "function", "expected a listener")
  local list = listeners[topic] or {}
  listeners[topic] = list
  -- The same function can listen twice, so each entry needs its own identity.
  local function entry(payload)
    return fn(payload)
  end
  list[#list + 1] = entry
  return function()
    for i, item in ipairs(list) do
      if item == entry then
        return table.remove(list, i) and nil
      end
    end
  end
end

---Answer the calls of the other side. The function can wait. Return a value, or
---nil and a reason. An error also reaches the caller as a reason.
---@param method string
---@param fn fun(payload: any): unknown, string?
---@return fun() remove
function M.handle(method, fn)
  named(method, "a method")
  assert(type(fn) == "function", "expected a handler")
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
---clients can be connected, and then the first reply counts.
---@param method string
---@param payload? unknown
---@param done? fun(result: any, reason?: string)
---@return any result
---@return string? reason
function M.call(method, payload, done)
  named(method, "a method")
  assert(done == nil or type(done) == "function", "expected a reply callback")
  payload = plain(payload)
  if combined then
    if not done then
      return run(method, payload)
    end
    -- The handler waits in a task of its own, not in the caller's.
    tasks._invoke(function()
      done(run(method, payload))
    end)
    return
  end
  if not done then
    return tasks.wait(function(resume)
      M.call(method, payload, resume)
    end)
  end
  requests = requests + 1
  local id = requests
  waiting[id] = done
  if not post { type = "request", id = id, method = method, payload = payload } then
    waiting[id] = nil
    done(nil, naive.role == "client" and "The connection was lost" or "No client is connected")
  end
end

---A table that the daemon writes and every client reads, for state that a client
---draws. A client that connects later receives what is there.
---@generic V
---@param name string
---@param changed? fun(key: string|integer, value?: any) Runs in the clients.
---@return {get: (fun(key: string|integer): any), set: fun(key: string|integer, value?: any)}
function M.shared(name, changed)
  local values = {}
  local S = {}
  function S.get(key)
    return values[key]
  end
  function S.set(key, value)
    assert(naive.role ~= "client", "only the daemon writes " .. name)
    assert(type(key) == "string" or math.type(key) == "integer", "expected a text or integer key")
    values[key] = plain(value)
    if combined then
      if changed then
        changed(key, values[key])
      end
    else
      M.emit(name, { key = key, value = value })
    end
  end
  if naive.role == "daemon" then
    M.handle(name, function()
      local entries = {}
      for key, value in pairs(values) do
        entries[#entries + 1] = { key = key, value = value }
      end
      return entries
    end)
  elseif naive.role == "client" then
    local function apply(entry)
      values[entry.key] = entry.value
      if changed then
        changed(entry.key, entry.value)
      end
    end
    M.on(name, apply)
    -- Changes are lost without a connection, so each new one starts over.
    local function load()
      M.call(name, nil, function(entries)
        if not entries then
          return
        end
        local old = values
        values = {}
        for _, entry in ipairs(entries) do
          apply(entry)
        end
        for key in pairs(old) do
          if values[key] == nil and changed then
            changed(key)
          end
        end
      end)
    end
    mirrors[#mirrors + 1] = load
    if send then
      load()
    end
  end
  return S
end

---Fail the calls that a connection leaves without an answer.
local function abandon()
  local lost = waiting
  waiting = {}
  for _, done in pairs(lost) do
    naive.defer(0, function()
      done(nil, "The connection was lost")
    end, true)
  end
end

---The host connects the other side here. `send` receives each message and, for a
---reply, the peer that asked. Call the returned function with each message that
---arrives and who sent it. Without `send`, the connection is over. A new one
---replaces it, and what arrives from an earlier one is ignored.
---@param to? fun(message: Naive.BridgeMessage, peer?: unknown)
---@return fun(message: Naive.BridgeMessage, peer?: unknown)?
function M._attach(to)
  assert(not combined, "a single process needs no connection")
  -- Calls made before the first connection still wait for it.
  if send or not to then
    abandon()
  end
  local pending = queue or {}
  send, queue = to, nil
  connection = connection + 1
  if not to then
    return
  end
  local current = connection
  for _, load in ipairs(mirrors) do
    load()
  end
  for _, message in ipairs(pending) do
    to(message)
  end
  return function(message, peer)
    -- Messages arrive outside of an action. Each one gets its own.
    naive.defer(0, function()
      if current ~= connection then
        return
      end
      if message.type == "event" then
        deliver(message.topic, message.payload)
      elseif message.type == "request" then
        local result, reason = run(message.method, message.payload)
        -- The handler can wait. Nobody on a later connection asked for this.
        if current == connection then
          post({ type = "reply", id = message.id, payload = result, error = reason }, peer)
        end
      else
        local done = waiting[message.id]
        waiting[message.id] = nil
        if done then
          done(message.payload, message.error)
        end
      end
    end, true)
  end
end

return M
