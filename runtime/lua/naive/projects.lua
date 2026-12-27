---A function that calls `done` once with absolute paths, best first.
---@alias Naive.ProjectSource fun(done: fun(paths: string[]))

local M = {}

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
  naive.bridge.handle("naive.projects.scratch", function()
    return naive.fs.tempdir(naive.paths.data(), prefix)
  end)
end

---Give a standalone conversation a persistent directory of its own.
function M.scratch(backend, options)
  local path, reason = naive.bridge.call("naive.projects.scratch")
  if not path then return naive.notify("Cannot create scratch directory · " .. reason) end
  naive.sessions.create({ cwd = path, backend = backend, options = options })
end

---Run a program on the workspace host that prints one path per line. Its absence is not an error.
---@param command string[]
---@param opts? {cwd?: string, env?: table<string, string>, stdin?: string, timeout?: integer}
---@return Naive.ProjectSource
function M.command(command, opts)
  opts = opts or { cwd = "/", timeout = 2000 }
  return function(done)
    naive.host.system(command, opts, function(result)
      ---@type string[]
      local paths = {}
      for path in result.stdout:gmatch("[^\r\n]+") do paths[#paths + 1] = path end
      done(paths)
    end)
  end
end

M.zoxide = M.command({ "zoxide", "query", "--list" })

---Directories directly under each NAIVE_PROJECTS root, by name.
---@type Naive.ProjectSource
function M.roots(done) naive.projects.scan(done) end

---@type Naive.ProjectSource[]
M.sources = { M.zoxide, M.roots }

---One destination per open project, including sessions in worktrees.
---@return Naive.Session[]
function M.recent()
  local by_root, list = {}, {}
  for _, session in ipairs(naive.sessions.list()) do
    local root = session.root
    if not scratch(root) then
      local index = by_root[root]
      if not index then
        list[#list + 1] = session
        by_root[root] = #list
      elseif session.visited >= list[index].visited then
        list[index] = session
      end
    end
  end
  return list
end

---@param done fun(projects: Naive.Project[])
function M.list(done)
  local sources = M.sources
  ---@type table<integer, string[]>
  local found = {}
  local waiting = #sources

  local function finish()
    ---@type Naive.Project[], table<string, true>
    local projects, seen = {}, {}
    ---@param path string
    ---@param open boolean
    local function add(path, open)
      if seen[path] or scratch(path) then return end
      seen[path] = true
      projects[#projects + 1] = { name = path:match("([^/]+)/?$") or path, path = path, open = open }
    end
    for _, session in ipairs(M.recent()) do add(session.root, true) end
    for i = 1, #sources do
      for _, path in ipairs(found[i]) do add(path, false) end
    end
    done(projects)
  end

  if waiting == 0 then return finish() end
  for i, source in ipairs(sources) do
    source(function(paths)
      if found[i] then return end
      found[i], waiting = paths, waiting - 1
      if waiting == 0 then finish() end
    end)
  end
end

return M
