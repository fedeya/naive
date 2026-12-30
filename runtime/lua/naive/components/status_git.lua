local state = naive.state
local scope = naive.scope("status_git", { clear = true, role = "client" })
local options = { equals = state.shallow_equal }
local target, request = naive.ui.demand(options)
local snapshot = state.atom(nil, options)
local attached = naive.workspace.attached

local function refresh(repo)
  local function git(...)
    local result = naive.host.system({ "git", ... }, { cwd = repo.cwd, host = repo.host, timeout = 2000 })
    if result and not result.error and result.code == 0 then return result.stdout end
  end
  local branch = git("branch", "--show-current")
  if not branch then
    snapshot:set(nil)
    return 30000
  end
  local name = branch:match("^[^\r\n]+") or "HEAD"
  local diff = git("diff", "--no-ext-diff", "--no-textconv", "--numstat")
  local added, removed
  if diff then
    added, removed = 0, 0
    for line in diff:gmatch("[^\n]+") do
      local a, r = line:match("^(%d+)\t(%d+)\t")
      if a then added, removed = added + tonumber(a), removed + tonumber(r) end
    end
  end
  local function publish(ahead)
    snapshot:set({ cwd = repo.cwd, host = repo.host, branch = name, added = added, removed = removed, ahead = ahead })
  end
  local previous = snapshot:get()
  publish(previous and previous.branch == name and previous.ahead or nil)
  local remote = git("for-each-ref", "--count=1", "--format=%(refname)", "refs/remotes")
  if not remote or remote == "" then return publish(nil) end
  publish(tonumber(git("rev-list", "--count", "HEAD", "--not", "--remotes") or ""))
end

scope:latest(function() return attached:get() and target:get() or nil end, function(repo)
  snapshot:set(nil)
  if repo then naive.task.every(5000, function() return refresh(repo) end) end
end)

return function(cwd, host)
  if not cwd then return {} end
  request({ cwd = cwd, host = host })
  local repo = snapshot:get()
  if repo and repo.cwd == cwd and repo.host == host then return repo end
  return {}
end
