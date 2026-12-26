-- Inspect and clean worktrees where their sessions run.
local idle = require("naive.idle")
local worktrees = require("naive.worktrees")
local bridge = naive.bridge
local M = {}
local running, cleaned = {}, {}
local day = 86400

local function inside(path, dir)
  return path == dir or path:sub(1, #dir + 1) == dir .. "/"
end

-- NUL records keep paths separate even when a name contains a newline. The first record is the main checkout.
local function linked(root)
  local result = naive.system(
    { "git", "worktree", "list", "--porcelain", "-z" },
    { cwd = root, binary = true, timeout = 10000 }
  )
  if result.error or result.code ~= 0 then
    return nil, result.error or result.stderr:match("[^\n]+") or "Could not list worktrees"
  end
  local rows, main = {}, nil
  for record in result.stdout:gmatch("(.-)%z%z") do
    local path = record:match("^worktree ([^%z]+)")
    if not path then
      return nil, "Invalid Git worktree list"
    end
    if not main then
      main = path
    elseif path:sub(1, 1) == "/" and not record:find("%zprunable") and not path:find("%c") then
      local branch = record:match("%zbranch refs/heads/([^%z]+)")
      rows[#rows + 1] = {
        path = path,
        branch = branch,
        record = record,
        locked = record:find("%zlocked") ~= nil,
      }
    end
  end
  if main ~= root then
    return nil, "Open the project from its main Git directory"
  end
  return rows
end

local inactive = { done = true, saved = true, interrupted = true, error = true }

local function snapshot(root)
  local sessions = naive.sessions.list()
  local writable = {}
  for _, s in ipairs(naive.sessions.list { writable = true }) do
    writable[s.id] = true
  end
  local pending = idle.pending(sessions)
  local terminals = naive.terminals.list()
  return function(row)
    if row.locked then
      return "Locked"
    end
    if naive.executable and inside(naive.executable, row.path) then
      return "Running Naive"
    end
    for _, term in ipairs(terminals) do
      if inside(term.cwd, row.path) then
        return "Terminal"
      end
    end
    local latest
    for _, s in ipairs(sessions) do
      if inside(s.cwd, row.path) then
        if s.root ~= root or not writable[s.id] then
          return "Other workspace"
        end
        if
          s.active
          or s.busy
          or s.queued
          or not s.ready
          or s.background > 0
          or pending[s.id]
          or idle.delegated(s)
          or #idle.schedules(s) > 0
          or not inactive[s.status]
        then
          return "Active"
        end
        if s.has_draft or s.send_failed then
          return "Draft"
        end
        if s.updated_at <= 0 then
          return "Unknown activity"
        end
        latest = math.max(latest or 0, s.updated_at)
      end
    end
    if not latest then
      return "No session"
    end
    local days = math.max(0, (os.time() - latest // 1000000) // day)
    return days == 0 and "Idle today" or ("Idle %dd"):format(days), days, latest
  end
end

---@return string? problem
local function measure(root, rows)
  local args = { "du", "-sk" }
  local paths = {}
  for _, row in ipairs(rows) do
    args[#args + 1] = row.path
    paths[row.path] = row
  end
  if #rows == 0 then
    return
  end
  local result = naive.system(args, { cwd = root, timeout = 600000 })
  for kb, path in result.stdout:gmatch("(%d+)\t([^\n]+)") do
    local row = paths[path]
    if row then
      local mib = tonumber(kb) / 1024
      row.size = mib >= 1024 and ("%.1f GiB"):format(mib / 1024) or ("%.1f MiB"):format(mib)
    end
  end
  if result.error or result.code ~= 0 then
    return result.error or "Some sizes unavailable"
  end
end

local function list(root, sizes)
  local rows, reason = linked(root)
  if not rows then
    return nil, reason
  end
  local problem = sizes and measure(root, rows) or nil
  local state = snapshot(root)
  for _, row in ipairs(rows) do
    row.state, row.days, row.latest = state(row)
  end
  table.sort(rows, function(a, b)
    if a.days ~= b.days then
      return (a.days or -1) > (b.days or -1)
    end
    return a.path < b.path
  end)
  return rows, problem
end

local function clean(root, row, policy)
  if running[row.path] then
    return false, "Cleanup already running"
  end
  running[row.path] = true
  local guard <close> = setmetatable({}, {
    __close = function()
      running[row.path] = nil
    end,
  })
  -- A stale Git registration can point at a replacement directory or a symlink.
  local git = naive.system(
    { "git", "rev-parse", "--path-format=absolute", "--show-toplevel", "--git-common-dir" },
    { cwd = row.path, timeout = 10000, binary = true }
  )
  if git.error or git.code ~= 0 or git.stdout ~= row.path .. "\n" .. root .. "/.git\n" then
    return false, "Checkout changed"
  end
  -- Recheck after the picker, previous jobs and Git calls have all yielded.
  local rows, reason = linked(root)
  if not rows then
    return false, reason
  end
  local registered = false
  for _, current in ipairs(rows) do
    if current.record == row.record then
      registered = true
      break
    end
  end
  if not registered or worktrees.policies[root] ~= policy then
    return false, "Worktree changed"
  end
  local state, days, latest = snapshot(root)(row)
  if not days then
    return false, state
  end
  if latest ~= row.latest then
    return false, "Session activity changed"
  end
  local result = naive.system(policy.command, { cwd = row.path, timeout = 600000 })
  if result.error or result.code ~= 0 then
    return false, result.error or result.stderr:match("[^\n]+") or "Cleanup failed"
  end
  cleaned[row.path] = latest
  return true
end

local function sweep()
  for root, policy in pairs(worktrees.policies) do
    if policy.after_days then
      local rows, reason = list(root)
      if not rows then
        naive.notify(reason, { kind = "error" })
      end
      local count = 0
      for _, row in ipairs(rows or {}) do
        if row.days and row.days >= policy.after_days and cleaned[row.path] ~= row.latest then
          local ok, why = clean(root, row, policy)
          if ok then
            count = count + 1
          else
            naive.notify(row.path .. " · " .. why)
          end
        end
      end
      if count > 0 then
        naive.notify(("Cleaned %d worktrees · %s"):format(count, root))
      end
    end
  end
  naive.defer(day * 1000, sweep)
end

---What a client shows of a worktree. The snapshot says which registration and
---activity that was, so each client confirms what it saw, whatever others list.
---@param row table
local function view(row)
  return {
    path = row.path,
    branch = row.branch,
    state = row.state,
    days = row.days,
    size = row.size,
    snapshot = naive.json.encode { record = row.record, latest = row.latest },
  }
end

---Find the worktree of a snapshot, unless Git now has something else there.
---@param args {root: string, snapshot: string}
---@return table? row With the activity that the client saw.
---@return string? reason
local function seen(args)
  local ok, saw = pcall(naive.json.decode, args.snapshot)
  if not ok or type(saw) ~= "table" then
    return nil, "Worktree changed"
  end
  local rows, reason = linked(args.root)
  for _, row in ipairs(rows or {}) do
    if row.record == saw.record then
      row.latest = saw.latest
      return row
    end
  end
  return nil, reason or "Worktree changed"
end

local function answer()
  bridge.handle("worktrees.list", function(args)
    local rows, reason = list(args.root, args.sizes)
    if not rows then
      return nil, reason
    end
    local views = {}
    for i, row in ipairs(rows) do
      views[i] = view(row)
    end
    return { rows = views, policy = worktrees.policies[args.root], problem = reason }
  end)

  -- Measure one worktree and check that nobody used it since the list.
  bridge.handle("worktrees.inspect", function(args)
    local row, reason = seen(args)
    if not row then
      return nil, reason
    end
    local problem = measure(args.root, { row })
    local state, days, latest = snapshot(args.root)(row)
    row.state = state
    if days and latest == row.latest then
      row.days = days
    elseif days then
      row.state = "Activity changed"
    end
    return { row = view(row), problem = problem }
  end)

  bridge.handle("worktrees.clean", function(args)
    local policy = worktrees.policies[args.root]
    if not policy then
      return nil, "Cleanup not configured"
    end
    local row, reason = seen(args)
    if not row then
      return nil, reason
    end
    local ok, why = clean(args.root, row, policy)
    if not ok then
      return nil, why
    end
    return true
  end)
end

---@param opts? Naive.WorktreesOptions
function M.setup(opts)
  if worktrees.enabled.daemon then
    return
  end
  worktrees.configure(opts)
  answer()
  worktrees.enabled.daemon = true
  for _, policy in pairs(worktrees.policies) do
    if policy.after_days then
      naive.defer(60000, sweep)
      break
    end
  end
end

return M
