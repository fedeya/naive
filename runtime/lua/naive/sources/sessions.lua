local conversation = require("naive.conversation")
local mentions = require("naive.mentions")
local projects = require("naive.projects")
local sessions = require("naive.sessions")

local M = { name = "sessions", trigger = "@" }

function M.enabled(ctx)
  return naive.tools.has("read_session", nil, ctx and ctx.session and ctx.session.host)
end

function M.complete(ctx)
  local query = naive.str.lower(ctx.query)
  local items = {}
  local space = ctx.cursor == #ctx.text and " " or ""
  local candidates, host = {}, ctx.session and ctx.session.host
  for _, session in ipairs(ctx.sessions or {}) do
    if session.host == host and session.id ~= (ctx.session and ctx.session.id) and (session.saved or session.busy or session.finished) then
      candidates[#candidates + 1] = session
    end
  end
  table.sort(candidates, sessions.by_activity)
  for _, session in ipairs(candidates) do
    local title, project = conversation.title(session), projects.label(session)
    if naive.str.lower(title):find(query, 1, true) or naive.str.lower(project):find(query, 1, true) then
      items[#items + 1] = {
        label = naive.str.truncate(title, 32), detail = "Session · " .. project,
        insert = mentions.reference(title, "session:" .. session.uuid) .. space,
      }
      if #items == (query == "" and 2 or 10) then break end
    end
  end
  return items
end

return M
