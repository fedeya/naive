return function(lent)
---@class Naive.MountedHost
---@field name? string Use it to route calls. Nil for the primary.
---@field label string
---@field remote boolean
---@field connected boolean

local connections = naive.state.atom({}, {equals = naive.state.shallow_equal})

---@class Naive.Hosts
---@field connections Naive.Observable<table<string, boolean>>
local M = { connections = connections }
local errors = {}
local primary = "local"
local mounted, pending, requests, catalogs = {}, {}, {}, {}

---@return Naive.MountedHost[] The primary, followed by the mounted hosts by name.
function M.list()
  local list = { { label = naive.host.remote and "remote" or primary, remote = naive.host.remote, connected = true } }
  for name, label in pairs(mounted) do
    list[#list + 1] = { name = name, label = label, remote = true, connected = true }
  end
  table.sort(list, function(a, b)
    return (a.name or "") < (b.name or "")
  end)
  return list
end

local function providers(name, names)
  local catalog = catalogs[name] or {}
  for _, backend in ipairs(names) do
    catalog[backend] = true
  end
  catalogs[name] = catalog
end

local function backends(name)
  local result = {}
  for backend in pairs(catalogs[name] or {}) do
    table.insert(result, backend)
  end
  table.sort(result)
  return result
end

local function connected(name)
  return mounted[name] ~= nil
end

M.connected = connected

local changed

function M.connect(opts, done)
  assert(naive.role == "client", "open Naive without --standalone to mount another computer")
  assert(not naive.host.remote, "mount from a local client")
  local name = opts.name
  assert(type(name) == "string" and name ~= "", "expected a host name")
  assert(utf8.len(name), "expected a UTF-8 host name")
  assert(name ~= primary, primary .. " always names this computer")
  assert(not mounted[name] and not pending[name], "host already attached or connecting")
  assert(not done or type(done) == "function", "expected a callback")
  assert(type(opts.key) == "string", "expected a pinned key")
  if not utf8.len(opts.key) then
    pending[name] = done or true
    changed(name, nil, "Invalid pinned key")
    return
  end
  local target = require("naive.remote.route")(opts, "host")
  target.name, target.key = name, opts.key
  pending[name] = done or true
  requests[#requests + 1] = { name = name, target = target }
end

function M.disconnect(name)
  assert(mounted[name] or pending[name], "unknown host")
  requests[#requests + 1] = { name = name }
end

local function drain()
  if #requests == 0 then
    return requests
  end
  local batch = requests
  requests = {}
  return batch
end

---@param name string
---@return string? reason Most recent connection failure, cleared on reconnect.
function M.last_error(name)
  return errors[name]
end

function changed(name, label, reason)
  if not label then
    catalogs[name] = nil
  end
  local done = pending[name]
  mounted[name], pending[name] = label, nil
  lent.bridge.host(name, label ~= nil)
  naive.defer(0, function()
    local online = {}
    for host in pairs(connections:get()) do online[host] = true end
    online[name] = label and true or nil
    errors[name] = reason
    connections:set(online)
    naive.ui.redraw()
    if type(done) == "function" then
      done(label ~= nil, reason)
    end
  end, true)
end

lent.hosts = {
  providers = providers,
  backends = backends,
  connected = connected,
  drain = drain,
  changed = changed,
}

return M
end
