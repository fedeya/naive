-- A turn can end while its commands still run. Tell listeners once the agent is
-- really done, so alerts do not each have to track both events.
---@type table<Naive.SessionId, {outcome: Naive.Outcome, delegated: boolean}>
local waiting = {}

local moves = require("naive.moves")
local M = {}

---Whether another session is waiting for this turn instead of the user. Once a
---task has reported, only the user can be waiting for another turn.
---@param session Naive.Session
---@return boolean
function M.delegated(session)
  return session.links ~= nil and session.links["naive:report"] == "pending"
end

local group = naive.group("idle", { clear = true })
group:on("session.finish", function(event)
  local session = event.session
  -- Its agent goes on in another directory, so nobody has to come back yet.
  if event.outcome == "completed" and moves.pending(session.id) then
    waiting[session.id] = nil
    return
  end
  local ended = { outcome = event.outcome, delegated = M.delegated(session) }
  if (session.background or 0) > 0 then
    waiting[session.id] = ended
  else
    waiting[session.id] = nil
    naive.emit("session.idle", { session = session, outcome = ended.outcome, delegated = ended.delegated })
  end
end, { desc = "Report agents without background work" })

group:on("session.background", function(event)
  local session = event.session
  local ended = waiting[session.id]
  -- A new prompt reports its own end.
  if not ended or session.busy or session.background > 0 then return end
  waiting[session.id] = nil
  naive.emit("session.idle", { session = session, outcome = ended.outcome, delegated = ended.delegated })
end, { desc = "Report agents whose background work ended" })

return M
