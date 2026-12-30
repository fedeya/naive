local conversation = require("naive.conversation")
local handoff = require("naive.handoff")

local link = "naive:claude:handoff"
local group = naive.scope("claude_moves", { clear = true, role = "daemon" })

group:on(naive.sessions.events.moved, function(event)
  local session = event.session
  if session.conversation_provider ~= "claude" or not session.native_id then
    return
  end
  if event.followed then
    if session.links[link] then
      naive.sessions.set_link(session.id, link)
    end
    return
  end
  if event.from_root ~= session.root then
    naive.sessions.set_link(session.id, link, session.native_id)
  end
end, { desc = "Remember when a Claude session changes projects" })

group:on(naive.sessions.events.started, function(event)
  local session = event.session
  local stale = session.links[link]
  if stale and session.conversation_provider == "claude" and session.native_id ~= stale then
    naive.sessions.set_link(session.id, link)
  end
end, { desc = "Clear completed Claude project handoffs" })

group:hook(naive.sessions.before_submit, function(event)
  local session = event.session
  local stale = session.links[link]
  if not stale or session.provider ~= "claude" then
    return
  end
  local same = session.conversation_provider == "claude" and session.native_id == stale
  local returning = conversation.switching(session) and event.resume == true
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
