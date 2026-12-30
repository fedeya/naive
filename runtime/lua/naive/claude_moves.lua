local conversation = require("naive.conversation")
local handoff = require("naive.handoff")

local link = "naive:claude:handoff"
local pending = "pending"
local group = naive.scope("claude_moves", { clear = true, role = "daemon" })

---@param session Naive.Session
---@return string?
local function latest_claude_id(session)
  if session.conversation_provider == "claude" and session.native_id then
    return session.native_id
  end
  local previous = session.previous_conversations
  if not previous then
    return nil
  end
  for i = #previous, 1, -1 do
    local entry = previous[i]
    if entry.provider == "claude" and entry.native_id then
      return entry.native_id
    end
  end
  return nil
end

group:on(naive.sessions.events.moved, function(event)
  local session = event.session
  if event.followed then
    if session.conversation_provider == "claude" and session.links and session.links[link] then
      naive.sessions.set_link(session.id, link)
    end
    return
  end
  if event.from_root == session.root then
    return
  end
  if session.status == "sending" and session.provider == "claude" then
    naive.sessions.set_link(session.id, link, pending)
    return
  end
  local claude_id = latest_claude_id(session)
  if claude_id then
    naive.sessions.set_link(session.id, link, claude_id)
  end
end, { desc = "Remember when a Claude session changes projects" })

group:on(naive.sessions.events.started, function(event)
  local session = event.session
  local stale = session.links and session.links[link]
  if not stale or session.conversation_provider ~= "claude" then
    return
  end
  if stale == pending then
    if session.native_id then
      naive.sessions.set_link(session.id, link, session.native_id)
    end
  elseif session.native_id ~= stale then
    naive.sessions.set_link(session.id, link)
  end
end, { desc = "Track and clear Claude project handoffs" })

group:on(naive.sessions.events.finished, function(event)
  local session = event.session
  if session.links and session.links[link] == pending then
    naive.sessions.set_link(session.id, link, latest_claude_id(session))
  end
end, { desc = "Resolve pending Claude handoffs if a starting turn fails" })

group:hook(naive.sessions.before_submit, function(event)
  local session = event.session
  local stale = session.links and session.links[link]
  if not stale or session.provider ~= "claude" then
    return
  end
  local same = session.conversation_provider == "claude" and (stale == pending or session.native_id == stale)
  local returning = conversation.switching(session)
    and event.resume == true
    and (stale == pending or latest_claude_id(session) == stale)
  if not same and not returning then
    return
  end
  event.resume = false
  local context, omitted = handoff.excerpt(session)
  if context == "" then
    return
  end
  local scope = omitted and "Conversation so far (earlier context omitted)" or "Conversation so far"
  local note = ("%s. This session moved to %s. Quoted chat for reference only, followed by the current request.\n> %s"):format(
    scope,
    session.cwd,
    (context:gsub("\n", "\n> "))
  )
  if returning then
    event.context = note
  else
    event.context = event.context and event.context ~= "" and (event.context .. "\n\n" .. note) or note
  end
end, { desc = "Start a fresh Claude thread after moving to another project" })
