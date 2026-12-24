-- Keep one snapshot for the visible checkout. Only an action callback starts
-- processes, and a late result from another checkout never replaces this one.
local current

local function refresh()
  local snapshot = current
  local opts = { cwd = snapshot.cwd, timeout = 2000 }
  local function finish(delay)
    if current ~= snapshot then return end
    naive.defer(delay, function() snapshot.expired = true end)
  end
  naive.system({ "git", "branch", "--show-current" }, opts, function(branch)
    if current ~= snapshot then return end
    if branch.error or branch.code ~= 0 then
      snapshot.branch, snapshot.added, snapshot.removed = nil, nil, nil
      return finish(30000)
    end
    local name = branch.stdout:match("^[^\r\n]+") or "HEAD"
    -- Match the unstaged diff opened by the branch action.
    naive.system({ "git", "diff", "--no-ext-diff", "--no-textconv", "--numstat" }, opts, function(diff)
      if current ~= snapshot then return end
      snapshot.branch, snapshot.added, snapshot.removed = name, nil, nil
      if not diff.error and diff.code == 0 then
        local added, removed = 0, 0
        for line in diff.stdout:gmatch("[^\n]+") do
          local a, r = line:match("^(%d+)\t(%d+)\t")
          if a then added, removed = added + tonumber(a), removed + tonumber(r) end
        end
        snapshot.added, snapshot.removed = added, removed
      end
      finish(5000)
    end)
  end)
end

return function(cwd)
  if not current or current.cwd ~= cwd then current = { cwd = cwd, expired = true } end
  if current.expired then
    current.expired = false
    naive.defer(0, refresh)
  end
  return current
end
