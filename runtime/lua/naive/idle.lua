---@type table<Naive.SessionId, {outcome: Naive.Outcome, turn_uuid: string, delegated: boolean}>
local waiting = {}

local moves = require("naive.moves")
local schedules = require("naive.schedules")
local M = {}

---Whether another session is waiting for this turn.
---@param session Naive.Session
---@return boolean
function M.delegated(session)
  return session.links ~= nil and session.links["naive:report"] == "pending"
end

---@param session Naive.Session
function M.subagent(session)
  return session.parent ~= nil and session.links ~= nil and session.links["naive:subagent"] ~= nil
end

---Index before splitting sessions by visibility or project.
---@param sessions Naive.Session[]
---@return table<Naive.SessionId, Naive.Session[]>
function M.pending(sessions)
  local parents = {}
  for _, child in ipairs(sessions) do
    if child.parent and M.delegated(child) then
      local children = parents[child.parent] or {}
      children[#children + 1] = child
      parents[child.parent] = children
    end
  end
  return parents
end

---@param session Naive.Session
function M.schedules(session)
  if not session.links or naive.g.schedules == false or schedules.paused(session) then return {} end
  return schedules.list(session)
end

---Work that continues automatically, even between turns. Timers and
---recurring watches can outlive a task and do not hold up its result.
---@param session Naive.Session
---@param pending table<Naive.SessionId, Naive.Session[]>
function M.waiting(session, pending)
  if session.send_failed or session.status == "needs_input" or session.status == "error"
    or session.status == "interrupted" then return false end
  if pending[session.id] or (session.background or 0) > 0 then return true end
  for _, entry in ipairs(M.schedules(session)) do
    if entry.action == "prompt" and entry.wait then return true end
  end
  return false
end

local function emit(session, ended)
  local announce = ended.outcome == "completed" and not ended.delegated and not M.subagent(session)
    and not M.waiting(session, M.pending(naive.sessions.list()))
  naive.emit("session.idle", {
    session = session, turn_uuid = ended.turn_uuid, outcome = ended.outcome,
    delegated = ended.delegated, announce = announce,
  })
  if naive.role == "daemon" then
    naive.bridge.emit("session.idle", {
      session = session.uuid, turn_uuid = ended.turn_uuid, outcome = ended.outcome,
      delegated = ended.delegated, announce = announce,
    })
  end
end

if naive.role == "client" then
  naive.bridge.on("session.idle", function(event, host)
    for _, session in ipairs(naive.sessions.list({ uuid = event.session })) do
      if session.host == host then
        event.session = session
        return naive.emit("session.idle", event)
      end
    end
  end, { host = true })
end

local group = naive.group("idle", { clear = true, role = "daemon" })
group:on("session.finish", function(event)
  local session = event.session
  if event.outcome == "completed" and moves.pending(session.id) then
    waiting[session.id] = nil
    return
  end
  local ended = { outcome = event.outcome, turn_uuid = event.turn_uuid, delegated = M.delegated(session) }
  if (session.background or 0) > 0 then
    waiting[session.id] = ended
  else
    waiting[session.id] = nil
    emit(session, ended)
  end
end, { desc = "Report agents without background work" })

group:on("session.background", function(event)
  local session = event.session
  local ended = waiting[session.id]
  if not ended or session.busy or session.background > 0 then return end
  waiting[session.id] = nil
  emit(session, ended)
end, { desc = "Report agents whose background work ended" })

return M
