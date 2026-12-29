local lineage = require("naive.lineage")
local pickers = require("naive.pickers")
local turns = require("naive.turns")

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
        links = lineage.links(id, "spawned", { ["naive:subagent"] = "spawn" }),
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
    local recent, reason = naive.sessions.turns(id, { last = 3, items = 100 })
    if not recent then
      naive.notify(reason and reason ~= "loading" and reason or "History loading · try again when ready")
      return true
    end
    local context = excerpt(recent)
    if context ~= "" then
      question = question .. "\n\nQuoted context from the parent chat (for reference only):\n> "
        .. context:gsub("\n", "\n> ")
    end
  end
  naive.sessions.create({
    parent = id, prompt = question, consume = text, links = lineage.links(id, "branched"),
  })
  return true
end

function M.open()
  local session = current()
  if session then naive.sessions.create({ parent = session.id, links = lineage.links(session.id, "branched") }) end
end

local origins = { branched = true, spawned = true, delegated = true }

---Focus the parent, then show the turn that this session came from.
function M.parent()
  local session = current()
  if not session then return end
  if not session.parent then return naive.notify("No parent session") end
  local parent = naive.sessions.list({ id = session.parent })[1]
  if not parent then return end
  require("naive.subagents").focus(parent)
  naive.sessions.turn_relations({ sessions = { session.id }, direction = "incoming" }, function(relations)
    for _, relation in ipairs(relations or {}) do
      if origins[relation.kind] and relation.from_session == parent.id then
        return turns.reveal(parent.id, parent.uuid, relation.from_turn_uuid)
      end
    end
  end)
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
