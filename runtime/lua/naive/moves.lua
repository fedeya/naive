-- A session can move while its conversation goes on. Its agent may leave for
-- another directory by itself, or ask Naive for a worktree of its own.
local M = {}

local group = naive.group("moves", { clear = true })

---@class Naive.WorktreeMove
---@field from string
---@field cwd? string Set once the worktree exists.
---@field left? integer Uncommitted files that stay behind.
---@field failed? string
---@field ended? boolean The turn that asked for it is over.
---@field moved? boolean The session works there. Its agent has not heard yet.

-- Moves that an agent asked for during its current turn.
---@type table<Naive.SessionId, Naive.WorktreeMove>
local jobs = {}

---@param id Naive.SessionId
---@return Naive.Session?
local function find(id)
  for _, session in ipairs(naive.sessions.list({ writable = true })) do
    if session.id == id then return session end
  end
end

---@param path string
---@return string
local function name(path) return path:match("([^/]+)/?$") or path end

---Whether a session continues by itself after this turn.
---@param id Naive.SessionId
---@return boolean
function M.pending(id) return jobs[id] ~= nil end

---@param job Naive.WorktreeMove
---@return string?
local function leftover(job)
  if not job.left or job.left == 0 then return end
  return ("%d uncommitted %s stayed in %s."):format(job.left, job.left == 1 and "file" or "files", job.from)
end

---Create the worktree at the last commit of the session.
---@param job Naive.WorktreeMove
---@param session Naive.Session
local function create(job, session)
  local function git(args) return naive.system({ "git", table.unpack(args) }, { cwd = job.from, timeout = 10000 }) end
  local head = git({ "rev-parse", "--verify", "HEAD" })
  local base = head.code == 0 and head.stdout:match("^%x+")
  if not base then
    job.failed = "A worktree needs a Git repository with a commit"
    return
  end
  -- Delegated tasks and moves share the way to create worktrees.
  require("naive.delegation").checkout(base)(job.from, function(checkout, reason)
    if not checkout then
      job.failed = reason or "unknown error"
    elseif checkout.cwd == job.from then
      job.failed = "A worktree needs a Git repository with a commit"
    else
      local status = git({ "status", "--porcelain" })
      job.left = status.code == 0 and select(2, status.stdout:gsub("[^\n]+", "")) or nil
      job.cwd = checkout.cwd
    end
  end, function() end, session)
end

---Tell the agent how its move ended. This starts its next turn.
---@param id Naive.SessionId
---@param job Naive.WorktreeMove
local function continue(id, job)
  local text
  if job.failed then
    text = ("Naive: could not move this session to a worktree. %s. It still works in %s."):format(job.failed, job.from)
  else
    local left = leftover(job)
    text = "Naive: this session now works in the new worktree " .. job.cwd .. ". Use paths inside it from now on."
      .. (left and " " .. left or "") .. " Continue with the task, if anything is left to do."
  end
  jobs[id] = nil
  naive.sessions.follow_up(id, text, {
    origin = { kind = "naive.move", data = { cwd = job.cwd, failed = job.failed } },
  })
end

local advance

---Go on with a move whose turn has ended.
---@param id Naive.SessionId
function advance(id)
  local job, session = jobs[id], find(id)
  if not job or not job.ended then return end
  if not session then
    jobs[id] = nil
  elseif not session.busy and (job.moved or job.failed) then
    -- A turn that the user started first keeps the message until it ends.
    continue(id, job)
  elseif job.cwd and not job.moved then
    naive.sessions.move(id, { cwd = job.cwd }, function(moved, reason)
      if moved then job.moved = true else job.failed = reason end
      -- Other listeners prepare the agent for its new directory first.
      naive.defer(0, function() advance(id) end, true)
    end)
  end
end

---Create a worktree now and move there when the turn ends.
---@param ctx Naive.AgentContext
---@param args table
function M.request(ctx, args)
  assert(next(args) == nil, "move_to_worktree takes no arguments")
  local id = ctx.session
  local session = assert(find(id), "Unknown session")
  assert(session.ready, "This session is still preparing its directory")
  -- An agent that left by itself decides where its next turn runs.
  assert(session.cwd == session.root, "This session already works outside its project directory, in " .. session.cwd)
  assert(not jobs[id], "This session is already moving")
  ---@type Naive.WorktreeMove
  local job = { from = session.cwd }
  jobs[id] = job
  naive.defer(0, function()
    local ok, reason = pcall(create, job, session)
    if not ok then job.failed = tostring(reason) end
    if jobs[id] == job then naive.defer(0, function() advance(id) end, true) end
  end, true)

  local deadline = os.time() + 40
  local function check()
    if job.failed then
      if jobs[id] == job then jobs[id] = nil end
      error(job.failed, 0)
    end
    if not job.cwd and os.time() < deadline then return naive.tools.wait(200, check) end
    return {
      cwd = job.cwd, status = job.cwd and "created" or "still creating the worktree",
      uncommitted = leftover(job),
      next = "End your turn now. Naive moves this session and sends you a message to continue there.",
    }
  end
  return check()
end

group:on("session.finish", function(event)
  local id = event.session.id
  local job = jobs[id]
  if not job then return end
  if event.outcome ~= "completed" then
    jobs[id] = nil
    if job.cwd and not job.moved then naive.notify("Did not move · kept worktree " .. name(job.cwd)) end
    return
  end
  job.ended = true
  advance(id)
end, { desc = "Move sessions to the worktree that their agent asked for" })

group:on("session.directory", function(event)
  naive.sessions.move(event.session.id, { cwd = event.cwd, followed = true })
end, { desc = "Follow agents to other directories" })

group:on("session.moved", function(event)
  if event.followed then
    -- Notices are short. The status line has the whole path.
    local title = not event.session.active and event.session.title
    naive.notify("Moved to " .. name(event.session.cwd) .. (title and " · " .. title or ""))
  end
end, { desc = "Tell when a session follows its agent" })

naive.transcript.origins["naive.move"] = function(item, view)
  local ui = require("naive.ui")
  local data = item.data.origin.data
  local label = data.failed and "Could not move to a worktree  " or "Moved to  "
  local room = view.width - 2 * naive.transcript.gutter - naive.str.width(label) - 4
  local detail = data.failed or data.cwd
  return { ui.fold {
    key = "move",
    summary = {
      ui.span("↳ ", data.failed and "warning" or "info"), ui.span(label, "muted"),
      ui.span(naive.str.truncate(detail, math.max(0, room), not data.failed and "start" or nil), "text"),
    },
    children = { ui.text(view.text(), { key = "text", guide = "muted" }) },
  } }
end

return M
