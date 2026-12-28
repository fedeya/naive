local M = {}

local source = "naive:source"

---Remember the latest turn of a session as the source of a new one. The link
---waits in the new session, across restarts, until its first turn is saved.
---@param id Naive.SessionId
---@param kind string Relation kind.
---@param links? table<string, string>
---@return table<string, string>
function M.links(id, kind, links)
  links = links or {}
  local turns = naive.sessions.turns(id, { last = 1, items = 0 })
  local turn = turns and turns[1]
  if turn and turn.uuid then
    links[source] = kind .. ":" .. turn.uuid
  end
  return links
end

local group = naive.group("lineage", { clear = true, role = "daemon" })

---The first turn that the agent accepted. A failed attempt before it is not
---saved.
---@param session Naive.Session
---@return string?
local function first(session)
  if session.has_older then
    return
  end
  for _, turn in ipairs(naive.sessions.turns(session.id, { items = 0 }) or {}) do
    if turn.accepted then
      return turn.uuid
    end
  end
end

group:on("session.start", function(event)
  local id = event.session.id
  local kind, from = (event.session.links[source] or ""):match("^(.+):([^:]+)$")
  if not kind then
    return
  end
  local to = first(event.session)
  if to then
    naive.sessions.relate_turns { from = from, to = to, kind = kind }
  end
  naive.sessions.set_link(id, source)
end, { desc = "Relate new sessions to the turn they came from" })

return M
