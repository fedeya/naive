local pickers = require("naive.pickers")

local M = {}

---@return Naive.Session?
local function current()
  local session = naive.sessions.list({ active = true })[1]
  if session then return session end
  naive.notify("Open a session first")
end

---@param id Naive.SessionId
---@param args string
---@param draft? string
local function spawn(id, args, draft)
  local agent, task = args:match("^%s*@?(%S+)%s*(.*)$")
  if not agent then return naive.notify("Usage: /spawn <agent[:model]> <task>") end
  local name, model = agent:match("^([^:]+):(.+)$")
  agent = name or agent
  local session = naive.sessions.list({ id = id })[1]
  for _, backend in ipairs(naive.backends.list(session and session.host)) do
    if agent == backend then
      if task == "" then return naive.notify("Add a task after " .. args:match("^%s*@?(%S+)")) end
      if model and not require("naive.sources.agents").offers(agent, model, session and session.host) then
        return naive.notify("Unknown model for " .. agent .. ": " .. model)
      end
      return naive.sessions.create({
        parent = id, backend = agent, background = true, prompt = task, consume = draft,
        options = model and { model = model } or nil,
        links = { ["naive:subagent"] = "spawn" },
      })
    end
  end
  naive.notify("Unknown agent: " .. agent)
end

function M.spawn(args)
  local session = current()
  if session then spawn(session.id, args) end
end

local excerpt = require("naive.conversation").excerpt

---@param id Naive.SessionId
---@param text string
---@return boolean
function M.submit(id, text)
  if text == "/spawn" or text:match("^/spawn%s") then
    spawn(id, text:sub(7), text)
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
  local parent = naive.sessions.list({ id = session.parent })[1]
  if parent then return require("naive.subagents").focus(parent) end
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
