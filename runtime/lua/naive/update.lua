local updating = false

local function failure_message(step, result)
  local reason = result.error or result.stderr:match("fatal:[^\n]*")
    or result.stderr:match("error[^\n]*") or result.stderr:match("[^\n]+")
  return step .. " failed · " .. (reason or "check the checkout")
end

-- Agents that keep working during a restart need nothing. These IDs cover a
-- standalone workspace and a version that cannot continue their turns. Only an
-- acknowledged turn can be continued. Never replay a draft or turn an
-- unanswered approval into permission to proceed.
local function interrupted_sessions()
  local ids = {}
  for _, session in ipairs(naive.sessions.list()) do
    if session.saved and session.status == "working" then
      ids[#ids + 1] = session.uuid
    end
  end
  if #ids > 0 then return "update:" .. table.concat(ids, ",") end
end

local function resume(id)
  naive.sessions.load(id)
  local turns = naive.sessions.turns(id, { last = 1, items = 0 })
  if not turns or not turns[1] then
    return naive.notify("Could not resume session " .. id .. " · check its history")
  end
  -- The agent may have finished between the snapshot and shutdown.
  if turns[1].status == "interrupted" then
    naive.sessions.follow_up(id, "Naive restarted for an update. Check the current state and "
      .. "continue the interrupted task. Do not repeat completed actions or assume pending approvals.")
  end
end

naive.on_restart(function(data)
  local ids = data:match("^update:(.+)$")
  if not ids then return end
  local wanted = {}
  for uuid in ids:gmatch("[^,]+") do wanted[uuid] = true end
  for _, session in ipairs(naive.sessions.list({ writable = true })) do
    if wanted[session.uuid] and session.saved and not session.busy then
      naive.defer(0, function() resume(session.id) end, true)
    end
  end
end)

local function busy()
  if #naive.terminals.list() > 0 then return "Open terminals" end
  for _, session in ipairs(naive.sessions.list()) do
    -- Preparing a directory runs in the workspace itself.
    if session.busy and not (naive.keeps_agents and session.status ~= "preparing") then
      return "Active sessions"
    end
  end
end

return function(force)
  if updating then return naive.notify("Update already in progress") end
  if not force then
    local reason = busy()
    if reason then return naive.notify(reason .. " · use :update! to force") end
  end
  -- The focused session and the terminal's launch directory can both be unrelated.
  local root, profile = (naive.executable or ""):match("^(.+)/target/([^/]+)/naive$")
  if profile ~= "debug" and profile ~= "release" then
    return naive.notify("Update requires a Cargo build in target/debug or target/release")
  end

  -- Hold the guard across all waits and release it on errors or cancellation.
  local progress
  updating = true
  local guard <close> = setmetatable({}, { __close = function()
    updating = false
    if progress then progress:close() end
  end })

  -- A simple notification provider can display each step without returning a handle.
  local function show(message, opts)
    if progress then
      progress:update(message, opts)
    else
      progress = naive.notify(message, opts)
    end
  end

  local function fail(message)
    show(message, { kind = "error", duration = 6000 })
    progress = nil
  end

  local function run(step, argv)
    local git = argv[1] == "git"
    show(step, { kind = "loading" })
    local result = naive.system(argv, {
      cwd = root,
      -- Never walk up to an enclosing repository if this checkout is missing.
      env = git and { GIT_DIR = ".git", GIT_WORK_TREE = ".", GIT_TERMINAL_PROMPT = "0" } or nil,
      timeout = git and 60000 or nil,
    })
    if result.error or result.code ~= 0 then return fail(failure_message(step, result)) end
    return result
  end

  local status = run("Checking Naive", { "git", "status", "--porcelain=v1", "--branch" })
  if not status then return end
  local branch, changes = status.stdout:match("^## ([^\n]+)\n(.*)$")
  if branch ~= "main" and not (branch and branch:match("^main%.%.%.")) then
    return fail("Update requires Naive's main branch")
  end
  if changes ~= "" then return fail("Update requires a clean Naive checkout") end

  local pull = { "git", "pull", "--ff-only", "--no-rebase", "--no-autostash", "origin", "main" }
  if not run("Updating Naive", pull) then return end
  local build = { "cargo", "build", "--locked", "--bin", "naive", "--target-dir", "target" }
  if profile == "release" then build[#build + 1] = "--release" end
  if not run("Building Naive", build) then return end
  show("Restarting Naive", { kind = "success" })
  progress = nil
  naive.restart({ force = force, data = interrupted_sessions() })
end
