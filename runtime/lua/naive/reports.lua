local M = {}

---@class Naive.TaskReport
---@field title string
---@field agent string Backend name.
---@field session string UUID of the session that ran the task.
---@field turn? string UUID of the turn that ended.
---@field source_turn? string UUID of the parent turn waiting on this task.
---@field status "completed"|"failed"|"interrupted"
---@field cwd? string Only when the task ran in another directory.
---@field background? boolean Whether the task left work running.
---@field text string

---@class Naive.AgentPrompt
---@field text string
---@field origin Naive.Origin

local function add_source(current, value)
  if type(value) == "table" then
    for _, item in ipairs(value) do current = add_source(current, item) end
    return current
  end
  if type(value) ~= "string" or current == value then return current end
  if not current then return value end
  if type(current) == "string" then return { current, value } end
  for _, existing in ipairs(current) do
    if existing == value then return current end
  end
  current[#current + 1] = value
  return current
end

---@param tasks Naive.TaskReport[]
---@return Naive.AgentPrompt
function M.results(tasks)
  local text = "Naive: " .. (#tasks == 1 and "a delegated task has" or #tasks .. " delegated tasks have")
    .. " finished. The quoted text was written by the agents, not by the user."
  local agents, source_turn = {}, nil
  for i, task in ipairs(tasks) do
    text = ("%s\n\n%s (%s, session_id %s) %s%s%s:\n"):format(text, task.title, task.agent, task.session, task.status,
      task.cwd and " in " .. task.cwd or "", task.background and ", with background work still running" or "")
    local first = #text + 1
    text = text .. "> " .. task.text:gsub("\n", "\n> ")
    agents[i] = {
      title = task.title, agent = task.agent, session = task.session, turn = task.turn, status = task.status,
      cwd = task.cwd, background = task.background or nil, first = first, last = #text,
    }
    source_turn = add_source(source_turn, task.source_turn)
  end
  return {
    text = text,
    origin = { kind = "naive.results", continues = true, source_turn = source_turn, data = { agents = agents } },
  }
end

---@param session Naive.Session Who sends it.
---@param message string
---@param own boolean Whether a parent continues its task, which knows about it.
---@param turn? string UUID of the turn that sends it.
---@return Naive.AgentPrompt
function M.message(session, message, own, turn)
  local intro = own and "" or ("Naive: message from another agent, not from the user. Session %s (session_id %s).\n\n"):format(
    session.title or "without a title", session.uuid)
  local text = intro .. message
  return { text = text, origin = { kind = "naive.messages", continues = true, data = { agents = {
    { title = session.title or "Untitled session", session = session.uuid, turn = turn, first = #intro + 1, last = #text },
  } } } }
end

---Join messages that waited for the same turn. Each one keeps its sender.
---@param messages Naive.AgentPrompt[]
---@return Naive.AgentPrompt
function M.join(messages)
  local text, agents, source_turn = "", {}, nil
  for i, message in ipairs(messages) do
    if i > 1 then text = text .. "\n\n" end
    for _, agent in ipairs(message.origin.data.agents) do
      local moved = {}
      for key, value in pairs(agent) do moved[key] = value end
      moved.first, moved.last = agent.first + #text, agent.last + #text
      agents[#agents + 1] = moved
    end
    source_turn = add_source(source_turn, message.origin.source_turn)
    text = text .. message.text
  end
  return {
    text = text,
    origin = { kind = "naive.messages", continues = true, source_turn = source_turn, data = { agents = agents } },
  }
end

---The agent that a row of these prompts names.
---@param item Naive.TranscriptItem
---@param key? string Block key at the anchor.
---@return {title: string, session: string}?
function M.agent(item, key)
  local origin = type(item.data) == "table" and item.data.origin
  if not origin or origin.kind ~= "naive.results" and origin.kind ~= "naive.messages" then return end
  return origin.data.agents[tonumber((key or ""):match("^%d+"))]
end

naive.on_client(function() require("naive.reports.client") end)

return M
