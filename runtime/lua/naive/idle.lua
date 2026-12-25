-- A turn can end while its commands still run. Tell listeners once the agent is
-- really done, so alerts do not each have to track both events.
---@type table<Naive.SessionId, Naive.Outcome>
local waiting = {}

local M = {}

---Whether the parent still has to hear about this turn. It calls the user back
---when it is done with the result, so the task itself stays quiet. Once it has
---reported, only the user can be waiting for another turn.
---@param session Naive.Session
---@return boolean
function M.reports(session)
  return session.links ~= nil and session.links["naive:report"] == "pending"
end

local group = naive.group("idle", { clear = true })
group:on("session.finish", function(event)
  local session = event.session
  if M.reports(session) then
    waiting[session.id] = nil
  elseif (session.background or 0) > 0 then
    waiting[session.id] = event.outcome
  else
    waiting[session.id] = nil
    naive.emit("session.idle", event)
  end
end, { desc = "Report agents without background work" })

group:on("session.background", function(event)
  local session = event.session
  local outcome = waiting[session.id]
  -- A new prompt reports its own end.
  if not outcome or session.busy or session.background > 0 then return end
  waiting[session.id] = nil
  naive.emit("session.idle", { session = session, outcome = outcome })
end, { desc = "Report agents whose background work ended" })

return M
