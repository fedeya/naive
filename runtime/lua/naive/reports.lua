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

local function collect_sources(list)
  local seen, turns = {}, {}
  for _, value in ipairs(list) do
    if type(value) == "string" and not seen[value] then
      seen[value] = true
      turns[#turns + 1] = value
    end
  end
  if #turns == 1 then return turns[1], nil end
  if #turns > 1 then return nil, turns end
end

---@param tasks Naive.TaskReport[]
---@return Naive.AgentPrompt
function M.results(tasks)
  local text = "Naive: " .. (#tasks == 1 and "a delegated task has" or #tasks .. " delegated tasks have")
    .. " finished. The quoted text was written by the agents, not by the user."
  local agents, sources = {}, {}
  for i, task in ipairs(tasks) do
    text = ("%s\n\n%s (%s, session_id %s) %s%s%s:\n"):format(text, task.title, task.agent, task.session, task.status,
      task.cwd and " in " .. task.cwd or "", task.background and ", with background work still running" or "")
    local first = #text + 1
    text = text .. "> " .. task.text:gsub("\n", "\n> ")
    agents[i] = {
      title = task.title, agent = task.agent, session = task.session, turn = task.turn, status = task.status,
      cwd = task.cwd, background = task.background or nil, first = first, last = #text,
    }
    if task.source_turn then sources[#sources + 1] = task.source_turn end
  end
  local source_turn, source_turns = collect_sources(sources)
  return {
    text = text,
    origin = {
      kind = "naive.results", continues = true, source_turn = source_turn, source_turns = source_turns,
      data = { agents = agents },
    },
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
  local text, agents, sources = "", {}, {}
  for i, message in ipairs(messages) do
    if i > 1 then text = text .. "\n\n" end
    for _, agent in ipairs(message.origin.data.agents) do
      local moved = {}
      for key, value in pairs(agent) do moved[key] = value end
      moved.first, moved.last = agent.first + #text, agent.last + #text
      agents[#agents + 1] = moved
    end
    if message.origin.source_turn then sources[#sources + 1] = message.origin.source_turn end
    for _, turn in ipairs(message.origin.source_turns or {}) do sources[#sources + 1] = turn end
    text = text .. message.text
  end
  local source_turn, source_turns = collect_sources(sources)
  return {
    text = text,
    origin = {
      kind = "naive.messages", continues = true, source_turn = source_turn, source_turns = source_turns,
      data = { agents = agents },
    },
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
