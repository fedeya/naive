-- OpenCode keeps its own directory for each session and resumes there. When
-- Naive moves a session, move that one too before the next prompt.
local link = "naive:opencode:move"
local group = naive.group("opencode_moves", { clear = true, role = "daemon" })

group:on("session.moved", function(event)
  local session = event.session
  if session.conversation_provider ~= "opencode" then return end
  -- The link survives a restart between the move and the prompt.
  if not event.followed then
    naive.sessions.set_link(session.id, link, "pending")
  elseif session.links[link] then
    naive.sessions.set_link(session.id, link)
  end
end, { desc = "Remember moves that OpenCode has not heard of" })

group:on("session.before_submit", function(event)
  local session = event.session
  if not session.links[link] or session.provider ~= "opencode" or session.conversation_provider ~= "opencode" then
    return
  end
  local result = naive.system({
    "opencode", "api", "POST", "/api/session/" .. session.native_id .. "/move",
    "--data", naive.json.encode({ directory = session.cwd }), "--standalone",
  }, { cwd = session.cwd, timeout = 30000 })
  if result.error or result.code ~= 0 then
    -- It would keep working in the old directory.
    local reason = result.error or result.stderr:match("[^\r\n]+") or "unknown error"
    error("OpenCode could not move to " .. session.cwd .. " · " .. reason, 0)
  end
  naive.sessions.set_link(session.id, link)
end, { desc = "Move OpenCode sessions along with Naive" })
