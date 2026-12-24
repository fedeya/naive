local pickers = require("naive.pickers")

local M = {}

---@return Naive.Session?
local function current()
  for _, session in ipairs(naive.sessions.list()) do
    if session.active then return session end
  end
  naive.notify("Open a session first")
end

---Only a registered agent at the start of the draft is a destination.
---@param text string
---@return string?, string?
function M.mention(text)
  local name, tail = text:match("^@(%S+)(.*)$")
  if not name then return end
  for _, backend in ipairs(naive.backends.list()) do
    if name == backend then return name, (tail:gsub("^%s+", "")) end
  end
end

local excerpt = require("naive.conversation").excerpt

---@param id Naive.SessionId
---@param text string
---@return boolean
function M.submit(id, text)
  local agent, task = M.mention(text)
  if agent then
    if task == "" then
      naive.notify("Add a task after @" .. agent)
    else
      naive.sessions.create({
        parent = id, backend = agent, background = true, prompt = task, consume = text,
      })
    end
    return true
  end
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
