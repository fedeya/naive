local M = {}

local group = naive.scope("moves", { clear = true, role = "daemon" })

---@class Naive.SessionMove
---@field from string
---@field cwd? string Set once the target directory exists.
---@field project? boolean Update the session's project to the target directory.
---@field left? integer Uncommitted files that stay behind.
---@field failed? string
---@field source_turn? string
---@field ended? boolean The turn that asked for it is over.
---@field moved? boolean The session works there. Its agent has not heard yet.

---@type table<Naive.SessionId, Naive.SessionMove>
local jobs = {}

---@param id Naive.SessionId
---@return Naive.Session?
local function find(id)
  return naive.sessions.list({ id = id, writable = true })[1]
end

---@param path string
---@return string
local function name(path) return path:match("([^/]+)/?$") or path end

---Whether a session continues by itself after this turn.
---@param id Naive.SessionId
---@return boolean
function M.pending(id) return jobs[id] ~= nil end

---@param job Naive.SessionMove
---@return string?
local function leftover(job)
  if not job.left or job.left == 0 then return end
  return ("%d uncommitted %s stayed in %s."):format(job.left, job.left == 1 and "file" or "files", job.from)
end

---Create the worktree at the last commit of the session.
---@param job Naive.SessionMove
---@param session Naive.Session
local function create(job, session)
  local function git(args) return naive.system({ "git", table.unpack(args) }, { cwd = job.from, timeout = 10000 }) end
  local head = git({ "rev-parse", "--verify", "HEAD" })
  local base = head.code == 0 and head.stdout:match("^%x+")
  if not base then
    job.failed = "A worktree needs a Git repository with a commit"
    return
  end
  require("naive.checkouts").git({ base = base })(job.from, function(checkout, reason)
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

---@param path string
---@return string
local function expand(path)
  if path == "~" or path:sub(1, 2) == "~/" then
    local home = os.getenv("HOME")
    if home and home ~= "" then path = home .. path:sub(2) end
  end
  path = path:gsub("/+$", "")
  return path == "" and "/" or path
end

---Tell the agent how its move ended. This starts its next turn.
---@param id Naive.SessionId
---@param job Naive.SessionMove
local function continue(id, job)
  local text
  if job.failed then
    local target = job.project and (job.cwd or "the requested project") or "a worktree"
    text = ("Naive: could not move this session to %s. %s. It still works in %s.")
      :format(target, job.failed, job.from)
  elseif job.project then
    text = "Naive: this session now works in project " .. job.cwd .. ". Use paths inside it from now on."
      .. " Continue with the task, if anything is left to do."
  else
    local left = leftover(job)
    text = "Naive: this session now works in the new worktree " .. job.cwd .. ". Use paths inside it from now on."
      .. (left and " " .. left or "") .. " Continue with the task, if anything is left to do."
  end
  jobs[id] = nil
  naive.sessions.follow_up(id, text, {
    origin = {
      kind = "naive.move",
      continues = not job.failed or nil,
      source_turn = job.source_turn,
      data = { cwd = job.cwd, project = job.project or nil, failed = job.failed },
    },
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
    continue(id, job)
  elseif job.cwd and not job.moved then
    naive.sessions.move(id, { cwd = job.cwd, project = job.project }, function(moved, reason)
      if moved then
        job.moved = true
        local live = find(id)
        if live then job.cwd = live.cwd end
      else
        job.failed = reason
      end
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
  assert(session.cwd == session.root, "This session already works outside its project directory, in " .. session.cwd)
  assert(not jobs[id], "This session is already moving")
  ---@type Naive.SessionMove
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

---Move to another project directory when the turn ends.
---@param ctx Naive.AgentContext
---@param args table
function M.project(ctx, args)
  for key in pairs(args) do
    assert(key == "path", "Unknown argument: " .. key)
  end
  assert(type(args.path) == "string" and args.path:find("%S"), "Expected path")
  local path = expand(args.path)
  assert(path:sub(1, 1) == "/", "Expected an absolute directory path")
  local id = ctx.session
  local session = assert(find(id), "Unknown session")
  assert(session.ready, "This session is still preparing its directory")
  assert(not jobs[id], "This session is already moving")
  local stat = naive.fs.stat(path)
  assert(stat and stat.type == "directory", "Directory not found: " .. path)
  assert(session.cwd ~= path or session.root ~= path, "This session already works in " .. path)
  jobs[id] = { from = session.cwd, cwd = path, project = true }
  return {
    cwd = path,
    project = name(path),
    status = "scheduled",
    next = "End your turn now. Naive moves this session and sends you a message to continue there.",
  }
end

group:on(naive.sessions.events.finished, function(event)
  local id = event.session.id
  local job = jobs[id]
  if not job then return end
  if event.outcome ~= "completed" then
    jobs[id] = nil
    if job.cwd and not job.moved and not job.project then
      naive.notify("Did not move · kept worktree " .. name(job.cwd))
    end
    return
  end
  job.source_turn = event.turn_uuid
  job.ended = true
  advance(id)
end, { desc = "Move sessions to the directory that their agent asked for" })

group:on(naive.sessions.events.directory_requested, function(event)
  naive.sessions.move(event.session.id, { cwd = event.cwd, followed = true })
end, { desc = "Follow agents to other directories" })

naive.on_client(function() require("naive.moves.client") end)

return M
