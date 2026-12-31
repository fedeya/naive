local state = naive.state
local scope = naive.scope("sidebar_branches", { clear = true, role = "client" })
local options = { equals = state.shallow_equal }
local target, request = naive.ui.demand(options)
local snapshot = state.atom({}, options)

local function refresh(repo)
  local result = naive.host.system({ "git", "worktree", "list", "--porcelain", "-z" }, {
    cwd = repo.root,
    host = repo.host,
    timeout = 2000,
  })
  if not result or result.error or result.code ~= 0 then
    snapshot:set {}
    return 30000
  end
  local branches = {}
  local path
  for field in result.stdout:gmatch("[^%z]+") do
    local tree = field:match("^worktree (.+)$")
    if tree then
      path = tree
      branches[path] = false
    elseif path then
      local name = field:match("^branch refs/heads/(.+)$")
      if name then
        branches[path] = name
      end
    end
  end
  snapshot:set(branches)
end

scope:latest(function()
  return naive.workspace.attached:get() and target:get() or nil
end, function(repo)
  snapshot:set {}
  if repo then
    naive.task.every(5000, function()
      return refresh(repo)
    end)
  end
end)

return function(project)
  if naive.g.statusline_git == false or not project or not project.root or project.key == "" then
    return
  end
  local repo = { root = project.root, host = project.host }
  request(repo)
  if state.shallow_equal(target:get(), repo) then
    return snapshot:get()
  end
end
