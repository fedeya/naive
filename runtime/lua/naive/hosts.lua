---@class Naive.MountedHost
---@field name? string Use it to route calls. Nil for the primary.
---@field label string
---@field remote boolean
---@field connected boolean

---@class Naive.Hosts
local M = {}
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

function M._providers(name, names)
  local catalog = catalogs[name] or {}
  for _, backend in ipairs(names) do
    catalog[backend] = true
  end
  catalogs[name] = catalog
end

function M._backends(name)
  local result = {}
  for backend in pairs(catalogs[name] or {}) do
    table.insert(result, backend)
  end
  table.sort(result)
  return result
end

function M._connected(name)
  return mounted[name] ~= nil
end

function M.connect(opts, done)
  assert(naive.role == "client", "open Naive without --standalone to mount another computer")
  assert(not naive.host.remote, "mount from a local client")
  local name = opts.name
  assert(type(name) == "string" and name ~= "", "expected a host name")
  assert(utf8.len(name), "expected a UTF-8 host name")
  assert(name ~= primary, primary .. " always names this computer")
  assert(not mounted[name] and not pending[name], "host already attached or connecting")
  assert(not done or type(done) == "function", "expected a callback")
  assert(
    type(opts.key) == "string" and type(opts.command) == "table" and #opts.command > 0,
    "expected a pinned key and command"
  )
  if not utf8.len(opts.key) then
    pending[name] = done or true
    M._changed(name, nil, "Invalid pinned key")
    return
  end
  local target = { name = name, key = opts.key, command = { table.unpack(opts.command) }, env = {} }
  for _, arg in ipairs(target.command) do
    assert(type(arg) == "string" and utf8.len(arg), "expected a UTF-8 command")
  end
  for k, v in pairs(opts.env or {}) do
    assert(type(k) == "string" and type(v) == "string" and utf8.len(k) and utf8.len(v), "expected a UTF-8 environment")
    target.env[k] = v
  end
  pending[name] = done or true
  requests[#requests + 1] = { name = name, target = target }
end

function M.disconnect(name)
  assert(mounted[name] or pending[name], "unknown host")
  requests[#requests + 1] = { name = name }
end

function M._drain()
  if #requests == 0 then
    return requests
  end
  local batch = requests
  requests = {}
  return batch
end

function M._changed(name, label, reason)
  if not label then
    catalogs[name] = nil
  end
  local done = pending[name]
  mounted[name], pending[name] = label, nil
  naive.bridge._host(name, label ~= nil)
  naive.defer(0, function()
    naive.ui.redraw()
    naive.emit("hosts.changed", { name = name, connected = label ~= nil, error = reason })
    if type(done) == "function" then
      done(label ~= nil, reason)
    end
  end, true)
end

return M
