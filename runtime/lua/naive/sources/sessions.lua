local conversation = require("naive.conversation")
local projects = require("naive.projects")
local sessions = require("naive.sessions")

local M = { name = "sessions", trigger = "@" }

-- Keep the selected title as a label. Only the UUID identifies the session.
local mention = "()@%[([^%[%]\r\n]+)%]%(session:([%x%-]+)%)()"

local function reference(title, uuid)
  local label = title:gsub("%c", " "):gsub("%[", "［"):gsub("%]", "］")
  return "@[" .. label .. "](session:" .. uuid .. ")"
end

function M.conceal(text)
  if not text:find("@[", 1, true) then return {} end
  local ranges = {}
  for start, label, _, finish in text:gmatch(mention) do
    ranges[#ranges + 1] = { start = start - 1, finish = finish - 1, text = "@" .. label }
  end
  return ranges
end

function M.enabled()
  for _, tool in ipairs(naive.tools.list()) do
    if tool.name == "read_session" then return true end
  end
  return false
end

function M.complete(ctx)
  local query = naive.str.lower(ctx.query)
  local items = {}
  local space = ctx.cursor == #ctx.text and " " or ""
  local candidates = {}
  for _, session in ipairs(ctx.sessions or {}) do
    if session.id ~= (ctx.session and ctx.session.id) and (session.saved or session.busy or session.finished) then
      candidates[#candidates + 1] = session
    end
  end
  table.sort(candidates, sessions.by_activity)
  for _, session in ipairs(candidates) do
    local title, project = conversation.title(session), projects.label(session)
    if naive.str.lower(title):find(query, 1, true) or naive.str.lower(project):find(query, 1, true) then
      items[#items + 1] = {
        label = naive.str.truncate(title, 32), detail = "Session · " .. project,
        insert = reference(title, session.uuid) .. space,
      }
      -- Leave room for files on the first page of an unfiltered menu.
      if #items == (query == "" and 2 or 10) then break end
    end
  end
  return items
end

return M
