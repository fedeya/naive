local conversation = require("naive.conversation")
local group = naive.group("handoff", { clear = true, role = "daemon" })
local M = { max_turns = 32, max_bytes = 48000, resume = true }

group:on("session.before_backend_change", function(event)
  event.remember = event.session.saved
end, { desc = "Remember options for each agent" })

local function resume(session)
  return M.resume and session.unseen_turns ~= nil and not session.send_failed
end

local function recent_turns(session, count)
  local id, limit, more = session.id, count + 1, session.has_older
  while true do
    local turns = assert(naive.sessions.turns(id, { last = limit, items = 1000 }))
    local recent = {}
    for i = #turns, 1, -1 do
      local turn = turns[i]
      if turn.accepted then table.insert(recent, 1, turn) end
      if #recent == count then return recent, turn.index > 1 or more end
    end
    local missing = count - #recent
    if not turns[1] or turns[1].index == 1 then
      if not more or session.older_failed then return recent, more end
      local changed, remaining = naive.sessions.load_older(id, missing)
      if not changed then return recent, more end
      more = remaining
      limit = limit + missing
    else
      -- Some loaded turns may have failed before acknowledgement.
      limit = math.min(limit * 2, turns[#turns].index)
    end
  end
end

group:on("session.before_submit", function(event)
  local session = event.session
  local from = session.conversation_provider
  if not conversation.switching(session) then return end

  event.resume = resume(session)
  local missed = event.resume and session.unseen_turns or nil
  local count = math.min(missed or math.huge, M.max_turns)
  if count <= 0 or M.max_bytes <= 0 then return end
  local recent, more = recent_turns(session, count)
  local context, clipped = conversation.excerpt(recent, M.max_bytes)
  if context == "" then return end
  local scope = missed and "Updates since your last turn" or "Conversation so far"
  if clipped or (missed and missed > #recent) or (not missed and more) then
    scope = scope .. " (earlier context omitted)"
  end
  event.context = ("%s. The last agent was %s. Quoted chat for reference only, followed by the current request.\n> %s")
    :format(scope, conversation.agent(from), (context:gsub("\n", "\n> ")))
end, { desc = "Continue the conversation on send" })

return M
