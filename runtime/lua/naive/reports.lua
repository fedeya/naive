-- What agents tell each other arrives as a prompt, because that is the only way
-- to wake one. Write those prompts and show each result or message as one row,
-- instead of as something that the user said.
local ui = require("naive.ui")
local conversation = require("naive.conversation")

local M = {}

---@class Naive.TaskReport
---@field title string
---@field agent string Backend name.
---@field session string UUID of the session that ran the task.
---@field status "completed"|"failed"|"interrupted"
---@field cwd? string Only when the task ran in another directory.
---@field background? boolean Whether the task left work running.
---@field text string

---@class Naive.AgentPrompt
---@field text string
---@field origin Naive.Origin

---@param tasks Naive.TaskReport[]
---@return Naive.AgentPrompt
function M.results(tasks)
  local text = "Naive: " .. (#tasks == 1 and "a delegated task has" or #tasks .. " delegated tasks have")
    .. " finished. The quoted text was written by the agents, not by the user."
  local agents = {}
  for i, task in ipairs(tasks) do
    text = ("%s\n\n%s (%s, session_id %s) %s%s%s:\n"):format(text, task.title, task.agent, task.session, task.status,
      task.cwd and " in " .. task.cwd or "", task.background and ", with background work still running" or "")
    local first = #text + 1
    text = text .. "> " .. task.text:gsub("\n", "\n> ")
    agents[i] = {
      title = task.title, agent = task.agent, session = task.session, status = task.status,
      cwd = task.cwd, background = task.background or nil, first = first, last = #text,
    }
  end
  return { text = text, origin = { kind = "naive.results", data = { agents = agents } } }
end

---@param session Naive.Session Who sends it.
---@param message string
---@param own boolean Whether a parent continues its task, which knows about it.
---@return Naive.AgentPrompt
function M.message(session, message, own)
  local intro = own and "" or ("Naive: message from another agent, not from the user. Session %s (session_id %s).\n\n"):format(
    session.title or "without a title", session.uuid)
  local text = intro .. message
  return { text = text, origin = { kind = "naive.messages", data = { agents = {
    { title = session.title or "Untitled session", session = session.uuid, first = #intro + 1, last = #text },
  } } } }
end

---Join messages that waited for the same turn. Each one keeps its sender.
---@param messages Naive.AgentPrompt[]
---@return Naive.AgentPrompt
function M.join(messages)
  local text, agents = "", {}
  for i, message in ipairs(messages) do
    if i > 1 then text = text .. "\n\n" end
    for _, agent in ipairs(message.origin.data.agents) do
      local moved = {}
      for key, value in pairs(agent) do moved[key] = value end
      moved.first, moved.last = agent.first + #text, agent.last + #text
      agents[#agents + 1] = moved
    end
    text = text .. message.text
  end
  return { text = text, origin = { kind = "naive.messages", data = { agents = agents } } }
end

local icons = { completed = "done", failed = "error", interrupted = "interrupted" }

---@param room integer
---@param mark Naive.Span
---@param title string
---@param detail string
---@param color Naive.Style
local function summary(room, mark, title, detail, color)
  local width = naive.str.width
  room = room - width(mark.text) - 1
  if room < width(detail) + 14 then detail = "" end
  if detail ~= "" then detail = "  " .. detail end
  return {
    mark, ui.span(" "), ui.span(naive.str.truncate(title, math.max(0, room - width(detail))), "text"),
    ui.span(detail, color),
  }
end

-- One row per agent. The keys start with its position, so that opening the row
-- can find the session.
local function rows(describe)
  return function(item, view)
    local text, blocks = view.text(), {}
    -- Leave room for the gutters and the fold marker.
    local room = view.width - 2 * naive.transcript.gutter - 2
    for i, agent in ipairs(item.data.origin.data.agents) do
      local mark, title, detail, color, body = describe(agent, text:sub(agent.first, agent.last))
      blocks[i] = ui.fold {
        key = tostring(i), summary = summary(room, mark, title, detail, color),
        children = { ui.text(body, { key = i .. ":text", format = "markdown", guide = "muted" }) },
      }
    end
    return blocks
  end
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

local origins = naive.transcript.origins

origins["naive.results"] = rows(function(agent, quote)
  local notes = {}
  if agent.cwd then notes[1] = "`" .. agent.cwd .. "`" end
  if agent.background then notes[#notes + 1] = "background work still running" end
  local body = quote:gsub("^> ?", ""):gsub("\n> ?", "\n")
  if #notes > 0 then body = table.concat(notes, " · ") .. "\n\n" .. body end
  return conversation.icons[icons[agent.status]] or conversation.icons.saved, agent.title,
    conversation.agent(agent.agent) .. " · " .. agent.status, agent.status == "completed" and "muted" or "warning", body
end)

origins["naive.messages"] = rows(function(agent, message)
  return ui.span("↳", "info"), "Message from " .. agent.title, "", "muted", message
end)

return M
