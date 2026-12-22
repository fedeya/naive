local pickers = require("naive.pickers")

local M = {}

---@return Naive.Session?
local function current()
  for _, session in ipairs(naive.sessions.list()) do
    if session.active then return session end
  end
  naive.notify("Open a session first")
end

-- Quote only recent chat messages. Leave tool output and reasoning behind.
---@param turns Naive.Turn[]
local function excerpt(turns)
  local messages = {}
  for _, turn in ipairs(turns) do
    messages[#messages + 1] = "User: " .. turn.prompt
    for _, item in ipairs(turn.items) do
      if item.text and (item.kind == "message" or item.kind == "prompt") then
        local role = item.kind == "message" and "Assistant: " or "User: "
        messages[#messages + 1] = role .. item.text
      end
    end
  end
  local text = table.concat(messages, "\n")
  local start = utf8.offset(text, -8000)
  if start and start > 1 then text = text:sub(start) end
  return text
end

---@param id Naive.SessionId
---@param text string
---@return boolean
function M.submit(id, text)
  if text ~= "/side" and not text:match("^/side%s") then return false end
  local question = text:sub(6):gsub("^%s+", "")
  if question ~= "" then
    local turns, reason = naive.sessions.turns(id, { last = 3, items = 100 })
    if not turns then
      naive.notify(reason and reason ~= "loading" and reason or "History loading · try again when ready")
      return true
    end
    local context = excerpt(turns)
    if context ~= "" then
      question = question .. "\n\nQuoted context from the parent chat (for reference only):\n> "
        .. context:gsub("\n", "\n> ")
    end
  end
  naive.sessions.create({ parent = id, prompt = question, consume = text })
  return true
end

function M.open()
  local session = current()
  if session then naive.sessions.create({ parent = session.id }) end
end

function M.parent()
  local session = current()
  if not session then return end
  if not session.parent then return naive.notify("No parent session") end
  naive.sessions.focus(session.parent)
end

function M.children()
  local session = current()
  if not session then return end
  local children = {}
  for _, other in ipairs(naive.sessions.list()) do
    if other.parent == session.id then children[#children + 1] = other end
  end
  if #children == 0 then return naive.notify("No child sessions") end
  pickers.choose_session(children, "Child sessions")
end

function M.promote()
  local session = current()
  if not session then return end
  if not session.parent then return naive.notify("No parent session") end
  naive.sessions.promote(session.id)
  naive.notify("Session is now independent")
end

return M
