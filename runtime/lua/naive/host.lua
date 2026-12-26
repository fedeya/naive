-- Files and programs of the computer where the sessions run. A client can be on
-- another one, so its `naive.fs` and `naive.system` see a different disk. In the
-- daemon and in a single process these are the same functions.
local bridge = naive.bridge

---@class Naive.HostServices
---@field remote boolean Whether the sessions run on another computer than this Lua state. The connection sets it.
local M = { remote = false }

local options = { cwd = true, env = true, stdin = true, timeout = true, binary = true }

-- JSON only carries text. Give each byte the code point with its number.
local function pack(bytes)
  return (bytes:gsub("[\128-\255]", function(byte)
    return utf8.char(byte:byte())
  end))
end
local function unpack(text)
  return (text:gsub("[\194-\195][\128-\191]", function(char)
    return string.char(utf8.codepoint(char))
  end))
end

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
  bridge.handle("naive.host.system", function(args)
    local opts = args.opts or {}
    local result = naive.system(args.command, opts)
    if opts.binary then
      result.stdout, result.stderr = pack(result.stdout or ""), pack(result.stderr or "")
    end
    return result
  end)
  bridge.handle("naive.host.read", function(path)
    local data, reason = naive.fs.read(path)
    if not data then
      return nil, reason
    end
    return pack(data)
  end)
  -- An index watches its directory, so searches share it for a while.
  local indexes = {}
  bridge.handle("naive.host.index", function(args)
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
  end)
elseif naive.role == "client" then
  function M.system(command, opts, done)
    opts = opts or {}
    for name in pairs(opts) do
      assert(options[name], "unknown option: " .. tostring(name))
    end
    local function finish(result, reason)
      if not result then
        return { error = reason, stdout = "", stderr = "" }
      end
      if opts.binary then
        result.stdout, result.stderr = unpack(result.stdout), unpack(result.stderr)
      end
      return result
    end
    local request = { command = command, opts = opts }
    if not done then
      return finish(bridge.call("naive.host.system", request))
    end
    bridge.call("naive.host.system", request, function(...)
      done(finish(...))
    end)
  end

  function M.read(path)
    local data, reason = bridge.call("naive.host.read", path)
    if not data then
      return nil, reason
    end
    return unpack(data)
  end

  function M.index(path)
    return function(query, limit)
      local paths, reason = bridge.call("naive.host.index", { path = path, query = query, limit = limit })
      return paths or error(reason, 0)
    end
  end
end

return M
