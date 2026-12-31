local link = "naive:opencode:move"
local group = naive.scope("moves.opencode", { clear = true, role = "daemon" })

group:on(naive.sessions.events.moved, function(event)
  local session = event.session
  if session.conversation_provider ~= "opencode" then
    return
  end
  if not event.followed then
    naive.sessions.set_link(session.id, link, "pending")
  elseif session.links[link] then
    naive.sessions.set_link(session.id, link)
  end
end, { desc = "Remember moves that OpenCode has not heard of" })

group:hook(naive.sessions.before_submit, function(event)
  local session = event.session
  if not session.links[link] or session.provider ~= "opencode" or session.conversation_provider ~= "opencode" then
    return
  end
  local result = naive.system({
    "opencode",
    "api",
    "POST",
    "/api/session/" .. session.native_id .. "/move",
    "--data",
    naive.json.encode { directory = session.cwd },
    "--standalone",
  }, { cwd = session.cwd, timeout = 30000 })
  if result.error or result.code ~= 0 then
    local reason = result.error or result.stderr:match("[^\r\n]+") or "unknown error"
    error("OpenCode could not move to " .. session.cwd .. " · " .. reason, 0)
  end
  naive.sessions.set_link(session.id, link)
end, { desc = "Move OpenCode sessions along with Naive" })
