return function(lent)
local bridge = naive.bridge

---@class Naive.HostServices
---@field remote boolean Whether the sessions run on another computer than this Lua state. The connection sets it.
local M = { remote = lent.remote_host == true }

local options = { cwd = true, env = true, stdin = true, timeout = true, binary = true }

if naive.role ~= "client" then
  ---Run a program where the sessions run. Without a callback, wait for its exit.
  ---@param command string[]
  ---@param opts? {cwd?: string, env?: table<string, string>, stdin?: string, timeout?: integer, binary?: boolean}
  ---@param done? fun(result: Naive.ProcessResult)
  ---@return Naive.ProcessResult?
  function M.system(command, opts, done)
    for name in pairs(opts or {}) do
      assert(options[name], "unknown option: " .. tostring(name))
    end
    if done then
      naive.system(command, opts, done)
      return
    end
    return naive.system(command, opts)
  end

  ---Read a regular file. A failure returns nil and a reason.
  ---@param path string
  ---@return string?, string?
  function M.read(path)
    return naive.fs.read(path)
  end

  ---Search the files of a directory, like `naive.fs.index`.
  ---@param path string
  ---@return fun(query: string, limit: integer): string[]
  function M.index(path)
    return naive.fs.index(path)
  end
end

if naive.role == "daemon" then
  local scope = naive.scope("host.bridge", { clear = true, role = "daemon" })
  scope:defer(bridge.handle("naive.host.system", function(args)
    return naive.system(args.command, args.opts or {})
  end))
  scope:defer(bridge.handle("naive.host.read", function(path)
    return naive.fs.read(path)
  end))
  local indexes = {}
  scope:defer(function()
    for _, entry in pairs(indexes) do naive.cancel_timer(entry.expire) end
  end)
  scope:defer(bridge.handle("naive.host.index", function(args)
    local entry = indexes[args.path]
    if not entry then
      entry = { search = naive.fs.index(args.path) }
      function entry.expire()
        indexes[args.path] = nil
      end
      indexes[args.path] = entry
    end
    naive.defer(60000, entry.expire)
    return entry.search(args.query, args.limit)
  end))
elseif naive.role == "client" then
  function M.system(command, opts, done)
    opts = opts or {}
    local forwarded = {}
    for name, value in pairs(opts) do
      assert(options[name] or name == "host", "unknown option: " .. tostring(name))
      if name ~= "host" then forwarded[name] = value end
    end
    local function finish(result, reason)
      if not result then
        return { error = reason, stdout = "", stderr = "" }
      end
      return result
    end
    local request = { command = command, opts = forwarded }
    if not done then
      return finish(bridge.call("naive.host.system", request, nil, opts))
    end
    bridge.call("naive.host.system", request, function(...)
      done(finish(...))
    end, opts)
  end

  function M.read(path, opts)
    return bridge.call("naive.host.read", path, nil, opts)
  end

  function M.index(path, opts)
    return function(query, limit)
      local paths, reason = bridge.call("naive.host.index", { path = path, query = query, limit = limit }, nil, opts)
      return paths or error(reason, 0)
    end
  end
end

function M.list_files(path, opts)
  opts = opts or {}
  return M.index(path, opts)(opts.query or "", opts.limit or 100)
end

return M
end
