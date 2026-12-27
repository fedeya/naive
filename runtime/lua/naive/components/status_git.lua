local current

local attached = true

local function refresh()
  local snapshot = current
  if not snapshot then return end
  local function git(args, done)
    naive.host.system({ "git", table.unpack(args) }, { cwd = snapshot.cwd, host = snapshot.host, timeout = 2000 }, function(result)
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

local function stop()
  naive.cancel_timer(refresh)
  current = nil
end

naive.on("workspace.focus", function(event)
  attached = event.attached
  if not attached then stop() end
end)

local request, pending = naive.ui.loader(function(_, target)
  local cwd, host = target.cwd, target.host
  if not attached or (current and current.cwd == cwd and current.host == host) then return end
  stop()
  if cwd then
    current = target
    refresh()
  end
end)

return function(cwd, host)
  if attached and ((current and current.cwd) ~= cwd or (current and current.host ~= host) or pending("repository")) then
    request("repository", { cwd = cwd, host = host })
  end
  if cwd then return current and current.cwd == cwd and current.host == host and current or {} end
end
