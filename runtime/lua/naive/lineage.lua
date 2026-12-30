local turns = require("naive.turns")

local M = {}

local source = "naive:source"

---Remember the latest accepted turn of a session as the source of a new one. A
---turn still being sent is not saved yet, and never will be if that fails. The
---link waits in the new session, across restarts, until its first turn is saved.
---@param id Naive.SessionId
---@param kind string Relation kind.
---@param links? table<string, string>
---@return table<string, string>
function M.links(id, kind, links)
  links = links or {}
  local turn = turns.latest(id, function(turn)
    return turn.accepted
  end)
  if turn then
    links[source] = kind .. ":" .. turn.uuid
  end
  return links
end

local group = naive.scope("lineage", { clear = true, role = "daemon" })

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

---@type table<Naive.SessionId, true>, table<Naive.SessionId, true>
local saving, retry = {}, {}
local uuid = ":(" .. ("[%x-]"):rep(36) .. ")"

---Relate the first turn to the source. The link then names both turns until
---the relation is saved, so that a retry cannot take a later turn. An event
---that arrives during a save tries once more if that save fails.
---@param event Naive.SessionEvent
local function relate(event)
  local id = event.session.id
  local function waiting()
    local session = naive.sessions.list({ id = id })[1]
    return session and session.links[source], session
  end
  local link, session = waiting()
  if not link then
    return
  end
  if saving[id] then
    retry[id] = true
    return
  end
  local kind, from, to = link:match("^(.+)" .. uuid .. uuid .. "$")
  if not kind then
    kind, from = link:match("^(.+)" .. uuid .. "$")
    to = kind and first(session)
    if not to then
      return
    end
    link = link .. ":" .. to
    naive.sessions.set_link(id, source, link)
  end
  saving[id] = true
  naive.sessions.relate_turns({ from = from, to = to, kind = kind }, function(saved, reason)
    local again = retry[id]
    saving[id], retry[id] = nil, nil
    if waiting() ~= link then
      return
    end
    if saved or reason == "Unknown turn" then
      naive.sessions.set_link(id, source)
    elseif again then
      relate(event)
    end
  end)
end

group:on(naive.sessions.events.started, relate, { desc = "Relate new sessions to the turn they came from" })
group:on(naive.sessions.events.finished, relate, { desc = "Retry a relation that was not saved" })

return M
