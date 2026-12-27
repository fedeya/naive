local bridge = naive.bridge

---@class Naive.HostServices
---@field remote boolean Whether the sessions run on another computer than this Lua state. The connection sets it.
local M = { remote = naive.remote_host == true }
naive.remote_host = nil

local options = { cwd = true, env = true, stdin = true, timeout = true, binary = true }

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
    local forwarded = {}
    for name, value in pairs(opts) do
      assert(options[name] or name == "host", "unknown option: " .. tostring(name))
      if name ~= "host" then forwarded[name] = value end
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
    local request = { command = command, opts = forwarded }
    if not done then
      return finish(bridge.call("naive.host.system", request, nil, opts))
    end
    bridge.call("naive.host.system", request, function(...)
      done(finish(...))
    end, opts)
  end

  function M.read(path, opts)
    local data, reason = bridge.call("naive.host.read", path, nil, opts)
    if not data then
      return nil, reason
    end
    return unpack(data)
  end

  function M.index(path, opts)
    return function(query, limit)
      local paths, reason = bridge.call("naive.host.index", { path = path, query = query, limit = limit }, nil, opts)
      return paths or error(reason, 0)
    end
  end
end

M.read_file = M.read

function M.list_files(path, opts)
  opts = opts or {}
  return M.index(path, opts)(opts.query or "", opts.limit or 100)
end

function M.git_status(cwd, opts)
  local result = M.system({ "git", "status", "--porcelain=v1", "-z" }, {
    cwd = cwd, host = opts and opts.host, binary = true,
  })
  if result.error or result.code ~= 0 then return nil, result.error or result.stderr end
  return result.stdout
end

return M
