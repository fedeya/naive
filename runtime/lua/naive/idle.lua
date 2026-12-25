-- A turn can end while its commands still run. Tell listeners once the agent is
-- really done, so alerts do not each have to track both events.
---@type table<Naive.SessionId, Naive.Outcome>
local waiting = {}

local group = naive.group("idle", { clear = true })
group:on("session.finish", function(event)
  local session = event.session
  if (session.background or 0) > 0 then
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
