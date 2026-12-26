-- Ask where the session runs, which can be another computer.
-- Keep one snapshot for the visible checkout. Only an action callback starts
-- processes, and a late result from another checkout never replaces this one.
local current

naive.on("workspace.focus", function(event)
  if not event.attached then current = nil end
end)

local function refresh()
  local snapshot = current
  if not snapshot then return end
  -- Later steps get nothing when a command fails.
  local function git(args, done)
    naive.host.system({ "git", table.unpack(args) }, { cwd = snapshot.cwd, timeout = 2000 }, function(result)
      if current ~= snapshot then return end
      local branch, added, removed, ahead = snapshot.branch, snapshot.added, snapshot.removed, snapshot.ahead
      done(not result.error and result.code == 0 and result.stdout or nil)
      if branch ~= snapshot.branch or added ~= snapshot.added or removed ~= snapshot.removed
        or ahead ~= snapshot.ahead then naive.ui.redraw() end
    end)
  end
  git({ "branch", "--show-current" }, function(branch)
    if not branch then
      snapshot.branch, snapshot.added, snapshot.removed, snapshot.ahead = nil, nil, nil, nil
      return naive.defer(30000, refresh)
    end
    local name = branch:match("^[^\r\n]+") or "HEAD"
    -- Match the unstaged diff opened by the branch action.
    git({ "diff", "--no-ext-diff", "--no-textconv", "--numstat" }, function(diff)
      if snapshot.branch ~= name then snapshot.ahead = nil end
      snapshot.branch, snapshot.added, snapshot.removed = name, nil, nil
      if diff then
        local added, removed = 0, 0
        for line in diff:gmatch("[^\n]+") do
          local a, r = line:match("^(%d+)\t(%d+)\t")
          if a then added, removed = added + tonumber(a), removed + tonumber(r) end
        end
        snapshot.added, snapshot.removed = added, removed
      end
      -- Compare with every remote branch, since a new branch has no upstream.
      -- Without remotes there is nowhere to push.
      git({ "for-each-ref", "--count=1", "--format=%(refname)", "refs/remotes" }, function(remote)
        if not remote or remote == "" then
          snapshot.ahead = nil
          return naive.defer(5000, refresh)
        end
        git({ "rev-list", "--count", "HEAD", "--not", "--remotes" }, function(count)
          snapshot.ahead = tonumber(count or "")
          naive.defer(5000, refresh)
        end)
      end)
    end)
  end)
end

return function(cwd)
  if not cwd then current = nil return end
  if not current or current.cwd ~= cwd then
    current = { cwd = cwd }
    naive.defer(0, refresh)
  end
  return current
end
