-- Inspect disk usage and clean idle worktrees
local idle = require("naive.idle")
local M = {}
local policies, running, cleaned = {}, {}, {}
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
  local progress = naive.notify("Measuring worktrees", { kind = "loading" })
  local result = naive.system(args, { cwd = root, timeout = 600000 })
  if progress then
    progress:close()
  end
  for kb, path in result.stdout:gmatch("(%d+)\t([^\n]+)") do
    local row = paths[path]
    if row then
      local mib = tonumber(kb) / 1024
      row.size = mib >= 1024 and ("%.1f GiB"):format(mib / 1024) or ("%.1f MiB"):format(mib)
    end
  end
  if result.error or result.code ~= 0 then
    naive.notify(result.error or "Some sizes unavailable")
  end
end

local function list(root, sizes)
  local rows, reason = linked(root)
  if not rows then
    return nil, reason
  end
  if sizes then
    measure(root, rows)
  end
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
  return rows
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
  if not registered or policies[root] ~= policy then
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
  for root, policy in pairs(policies) do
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

local function command(arg)
  if arg and arg ~= "" and arg ~= "size" then
    return naive.notify("Use :worktrees or :worktrees size")
  end
  local root
  for _, s in ipairs(naive.sessions.list()) do
    if s.active then
      root = s.root
    end
  end
  if not root then
    return naive.notify("Open a project first")
  end
  local rows, reason = list(root, arg == "size")
  if not rows then
    return naive.notify(reason)
  end
  local policy = policies[root]
  local row = naive.ui.select(rows, {
    header = "Worktrees",
    prompt = root,
    expanded = true,
    empty = "No linked worktrees",
    action = "inspect",
    search_detail = true,
    format_item = function(item)
      local detail = item.size and item.size .. " · " .. item.state or item.state
      return item.branch or item.path:match("[^/]+$"), detail
    end,
    preview = function(item)
      local action = not item.days and "Protected"
        or not policy and "Cleanup not configured"
        or policy.after_days and ("Auto cleanup after %d idle days"):format(policy.after_days)
        or "Manual cleanup"
      return item.path
        .. "\n\n"
        .. item.state
        .. "\n"
        .. action
        .. (item.size and "\n\nDisk usage · " .. item.size or "\n\nEnter to measure disk usage")
    end,
  })
  if not row then
    return
  end
  if not row.size then
    measure(root, { row })
    local state, days, latest = snapshot(root)(row)
    if not days or latest ~= row.latest then
      row.state, row.days = days and "Activity changed" or state, nil
    end
  end
  local choices = { "Close" }
  if row.days and policy then
    choices[2] = "Run cleanup"
  end
  local choice = naive.ui.select(choices, {
    header = row.size or "Size unavailable",
    prompt = row.path,
    action = "choose",
    format_item = function(item)
      if item == choices[2] then
        return "Run cleanup · " .. table.concat(policy.command, " ")
      end
      return "Close · " .. row.state
    end,
  })
  if choice == "Run cleanup" then
    local ok, why = clean(root, row, policy)
    naive.notify(ok and "Cleanup completed" or why, { kind = ok and "success" or "error" })
  end
end

local enabled = false

function M.is_enabled()
  return enabled
end

---@class Naive.WorktreeCleanup
---@field command string[] Trusted program and arguments. Runs in the linked checkout.
---@field after_days? integer Omit for manual cleanup only.

local function policy(root, options)
  assert(
    type(root) == "string" and root:sub(1, 1) == "/" and root:sub(-1) ~= "/",
    "Expected an absolute project root without trailing slash"
  )
  for key in pairs(options) do
    assert(key == "command" or key == "after_days", "Unknown cleanup option: " .. tostring(key))
  end
  local argv, days = options.command, options.after_days
  assert(
    type(argv) == "table" and type(argv[1]) == "string" and argv[1]:sub(1, 1) == "/",
    "Use an absolute cleanup executable"
  )
  local count = 0
  for index, arg in pairs(argv) do
    assert(math.type(index) == "integer" and index > 0 and type(arg) == "string", "Expected an argument list")
    count = count + 1
  end
  for i = 1, count do
    assert(argv[i], "Missing cleanup argument")
  end
  assert(days == nil or (math.type(days) == "integer" and days > 0), "Expected a positive number of idle days")
  return { command = { table.unpack(argv) }, after_days = days }
end

---Enable inspection. Only projects with an explicit cleanup policy can run a program.
---@param opts? {cleanup?: table<string, Naive.WorktreeCleanup>}
function M.setup(opts)
  if enabled then
    assert(opts == nil, "Worktrees already enabled")
    return
  end
  opts = opts or {}
  for key in pairs(opts) do
    assert(key == "cleanup", "Unknown worktrees option: " .. tostring(key))
  end
  -- Validate every project before registering anything so pack can retry a failed setup.
  local projects, automatic = {}, false
  for root, options in pairs(opts.cleanup or {}) do
    projects[root] = policy(root, options)
    if projects[root].after_days then
      automatic = true
    end
  end
  naive.commands.add("worktrees", command, { desc = "Inspect linked worktrees [size]", args = "optional" })
  policies = projects
  enabled = true
  if automatic then
    naive.defer(60000, sweep)
  end
end

return M
