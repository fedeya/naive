local schedules = require("naive.schedules")
local idle = require("naive.idle")
local M = {}
local kind = "session"
local outcomes = { done = "completed", interrupted = "interrupted", error = "failed" }

local function named(title)
  return title and title:gsub("[%s%c]+", " ") or "Untitled session"
end

---@param title? string
---@param uuid string
---@param what string
---@param outcome string
local function about(title, uuid, what, outcome)
  return {
    session_id = uuid, outcome = outcome,
    text = ('Session "%s" (session_id %s) %s.'):format(named(title), uuid, what),
    label = naive.str.truncate(named(title), 24) .. " · " .. outcome,
  }
end

---@param target Naive.Session
---@param outcome string
local function ended(target, outcome)
  local background = (target.background or 0) > 0 and ", with background work still running" or ""
  return about(target.title, target.uuid, "finished its turn: " .. outcome .. background, outcome)
end

---Run the schedules that waited for a turn of this session.
---@param target Naive.Session As it was when the turn ended.
---@param outcome Naive.Outcome
---@return integer count
function M.finished(target, outcome)
  if outcome == "completed" and idle.pending(naive.sessions.list())[target.id] then return 0 end
  return schedules.happened(kind, target.uuid, ended(target, outcome))
end

---What to pass as the `wait` of a schedule that runs once a session finishes a turn.
---@param uuid string
---@param owner? Naive.SessionId Who waits. A session cannot wait for itself.
---@return Naive.ScheduleWait wait
---@return string? note For an agent, when the session is not in a turn.
function M.wait(uuid, owner)
  local target = uuid and naive.sessions.list({ uuid = uuid })[1]
  assert(target, "Unknown session")
  assert(target.id ~= owner, "Choose another session")
  return {
    on = kind, key = target.uuid, name = target.title and named(target.title),
    when = ('when "%s" (session_id %s) finishes a turn'):format(named(target.title), target.uuid),
    state = target.busy and { running = true } or nil,
  }, not target.busy and "That session is idle now, so this waits for the end of its next turn." or nil
end

---Run the schedules whose session stopped without saying so. A turn can end
---without its event, for example across a restart, and a deleted session never
---has another one.
function M.check()
  if naive.g.schedules == false then return end
  local waiting = schedules.waiting(kind)
  if #waiting == 0 then return end
  local sessions = naive.sessions.list()
  local pending = idle.pending(sessions)
  for _, entry in ipairs(waiting) do
    local wait, target = entry.wait, nil
    for _, other in ipairs(sessions) do
      if other.uuid == wait.key then target = other end
    end
    local function this(other, session) return other.id == entry.id and session.id == entry.session.id end
    local running = wait.state and wait.state.running
    if not target then
      schedules.happened(kind, this, about(wait.name, wait.key, "no longer exists", "deleted"))
    elseif target.busy and not running then
      wait.state = { running = true }
      schedules.save(entry.session.id, entry)
    elseif not target.busy and running and outcomes[target.status]
      and not (target.status == "done" and pending[target.id]) then
      schedules.happened(kind, this, ended(target, outcomes[target.status]))
    end
  end
end

local group = naive.scope("waits.session", { clear = true, role = "daemon" })
group:on(naive.sessions.events.finished, function(event)
  if naive.g.schedules ~= false then M.finished(event.session, event.outcome) end
end, { desc = "Run schedules that waited for a turn" })
group:watch(naive.workspace.active_session, function(value)
  if value then M.check() end
end, { name = "workspace.active_session", immediate = true, desc = "Check the sessions that schedules wait for" })
group:watch(naive.workspace.daemon_ready, function(value)
  if value then M.check() end
end, { name = "workspace.daemon_ready", immediate = true, desc = "Check the sessions that schedules wait for" })

return M
