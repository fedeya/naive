---A function that calls `done` once with absolute paths, best first.
---@alias Naive.ProjectSource fun(done: fun(paths: string[]), opts?: {host?: string})

local M = {}

---@param path string
---@param host? string
---@return string
function M.short(path, host)
  local home = not host and os.getenv("HOME")
  if home and home ~= "" and (path == home or path:sub(1, #home + 1) == home .. "/") then
    return "~" .. path:sub(#home + 1)
  end
  return path
end

---@type integer Milliseconds to wait for the projects of a mounted computer.
M.timeout = 3000

---@param host? string|boolean Nil or false for the primary, a name, or true for every computer.
---@return (string|false)[]
function M.hosts(host)
  if host ~= true then return { host or false } end
  local names = { false }
  if naive.role ~= "daemon" then
    for _, entry in ipairs(naive.hosts.list()) do
      if entry.name then names[#names + 1] = entry.name end
    end
  end
  return names
end

---@return string? host Of the active session.
function M.active_host()
  local session = naive.sessions.list({ active = true })[1]
  return session and session.host
end

---Name something together with its computer. What is here needs no name.
---@param text string
---@param host? string
---@return string
function M.on(text, host)
  return host and text .. " · " .. host or text
end

function M.resume(host, path)
  local best
  for _, s in ipairs(naive.sessions.list()) do
    if s.host == host and (s.root == path or s.cwd == path) then
      if not best or s.visited > best.visited or (s.visited == best.visited and s.updated_at >= best.updated_at) then
        best = s
      end
    end
  end
  if best then return naive.sessions.focus(best.id) end
  naive.sessions.create { host = host, cwd = path }
end

local prefix = ".naive-scratch-"
local length = #prefix + 8

---@param path string
---@return boolean
local function scratch(path)
  if not path:find(prefix, 1, true) then return false end
  local name = path:match("([^/]+)/?$")
  return name ~= nil and #name == length and name:sub(1, #prefix) == prefix
end

---@param session Naive.Session
---@return string
function M.label(session)
  return scratch(session.root) and "No project" or session.project
end

---What sessions of one project have in common. Those without a project share one.
---@param session Naive.Session
---@return string
function M.key(session)
  return scratch(session.root) and "" or session.root
end

if naive.role ~= "client" then
  local scope = naive.scope("projects.bridge", { clear = true, role = "daemon" })
  scope:defer(naive.bridge.handle("naive.projects.scratch", function()
    return naive.fs.tempdir(naive.paths.data(), prefix)
  end))
end

---Give a standalone conversation a persistent directory of its own.
---@param backend? string
---@param options? table<string, string>
---@param host? string|false Defaults to the computer of the active session. False is the primary.
function M.scratch(backend, options, host)
  if host == nil then host = M.active_host() end
  host = host or nil
  local path, reason = naive.bridge.call("naive.projects.scratch", nil, nil, { host = host })
  if not path then return naive.notify("Cannot create scratch directory · " .. reason) end
  naive.sessions.create({ cwd = path, host = host, backend = backend, options = options })
end

local scoped = setmetatable({}, { __mode = "k" })

---Let a source search mounted computers too. It receives `opts.host` for each of
---them and must report paths of that computer. Other sources only cover the primary.
---@param source Naive.ProjectSource
---@return Naive.ProjectSource
function M.on_hosts(source)
  scoped[source] = true
  return source
end

---Run a program on the workspace host that prints one path per line. Its absence is not an error.
---@param command string[]
---@param opts? {cwd?: string, env?: table<string, string>, stdin?: string, timeout?: integer}
---@return Naive.ProjectSource
function M.command(command, opts)
  opts = opts or { cwd = "/", timeout = 2000 }
  return M.on_hosts(function(done, scope)
    local request = opts
    if scope and scope.host then
      request = { host = scope.host }
      for key, value in pairs(opts) do request[key] = value end
    end
    naive.host.system(command, request, function(result)
      ---@type string[]
      local paths = {}
      for path in result.stdout:gmatch("[^\r\n]+") do paths[#paths + 1] = path end
      done(paths)
    end)
  end)
end

M.zoxide = M.command({ "zoxide", "query", "--list" })

---Directories directly under each NAIVE_PROJECTS root, by name.
---@type Naive.ProjectSource
M.roots = M.on_hosts(function(done, opts) naive.projects.scan(done, opts) end)

---@type Naive.ProjectSource[]
M.sources = { M.zoxide, M.roots }

---One destination per open project, including sessions in worktrees.
---@return Naive.Session[]
function M.recent()
  local by_root, list = {}, {}
  for _, session in ipairs(naive.sessions.list()) do
    local root = session.root
    if not scratch(root) then
      root = (session.host or "") .. "\0" .. root
      local index = by_root[root]
      if not index then
        list[#list + 1] = session
        by_root[root] = #list
      elseif (session.visited or 0) >= (list[index].visited or 0) then
        list[index] = session
      end
    end
  end
  return list
end

---@param done fun(projects: Naive.Project[])
---@param opts? {host?: string|boolean} The primary by default, a mounted computer, or true for all of them.
function M.list(done, opts)
  local hosts = M.hosts(opts and opts.host)
  ---@type {host?: string, paths?: string[], source: Naive.ProjectSource}[]
  local lookups = {}
  for _, host in ipairs(hosts) do
    for _, source in ipairs(M.sources) do
      if not host or scoped[source] then lookups[#lookups + 1] = { host = host or nil, source = source } end
    end
  end
  local waiting, give_up = #lookups, nil

  local function finish()
    if give_up then naive.cancel_timer(give_up) end
    ---@type Naive.Project[], table<string, true>, table<string, true>
    local projects, seen, wanted = {}, {}, {}
    for _, host in ipairs(hosts) do wanted[host or ""] = true end
    ---@param path string
    ---@param open boolean
    ---@param host? string
    local function add(path, open, host)
      local key = (host or "") .. "\0" .. path
      if seen[key] or scratch(path) then return end
      seen[key] = true
      projects[#projects + 1] = { name = path:match("([^/]+)/?$") or path, path = path, open = open, host = host }
    end
    for _, session in ipairs(M.recent()) do
      if wanted[session.host or ""] then add(session.root, true, session.host) end
    end
    for _, lookup in ipairs(lookups) do
      for _, path in ipairs(lookup.paths or {}) do add(path, false, lookup.host) end
    end
    done(projects)
  end

  if waiting == 0 then return finish() end
  local function answer(lookup, paths)
    if lookup.paths then return end
    lookup.paths, waiting = paths, waiting - 1
    if waiting == 0 then finish() end
  end
  if #hosts > 1 or hosts[1] then
    give_up = function()
      give_up = nil
      for _, lookup in ipairs(lookups) do
        if lookup.host then answer(lookup, {}) end
      end
    end
    naive.defer(M.timeout, give_up)
  end
  for _, lookup in ipairs(lookups) do
    lookup.source(function(paths) answer(lookup, paths) end, { host = lookup.host })
  end
end

return M
