-- What agents tell each other arrives as a prompt, because that is the only way
-- to wake one. Write those prompts and show them as one row that opens the
-- original session, instead of as something that the user said.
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

local by_agents = " finished. The quoted text was written by the agents, not by the user."
local from_agent = "Naive: message from another agent, not from the user. Session "
local running = ", with background work still running"

local function line(text)
  return (text:gsub("%s+", " "))
end

---@param tasks Naive.TaskReport[]
---@return string
function M.write(tasks)
  local parts = { "Naive: " .. (#tasks == 1 and "a delegated task has" or #tasks .. " delegated tasks have") .. by_agents }
  for _, task in ipairs(tasks) do
    parts[#parts + 1] = ("%s (%s, session_id %s) %s%s%s:\n> %s"):format(
      line(task.title), task.agent, task.session, task.status, task.cwd and " in " .. task.cwd or "",
      task.background and running or "", (task.text:gsub("\n", "\n> ")))
  end
  return table.concat(parts, "\n\n")
end

---Read a report back. The agent keeps only its text, so this also works for a
---conversation loaded after a restart. Anything unexpected is not a report.
---@param text string
---@return Naive.TaskReport[]?
function M.read(text)
  local first, rest = text:match("^(Naive: [^\n]*)\n\n(.*)$")
  if not first or first:sub(-#by_agents) ~= by_agents then return end
  local tasks, task, quote = {}, nil, {}
  local function finish()
    if task then task.text = table.concat(quote, "\n") end
    quote = {}
  end
  for row in (rest .. "\n"):gmatch("(.-)\n") do
    if task and row:sub(1, 1) == ">" then
      quote[#quote + 1] = row:gsub("^> ?", "")
    elseif row ~= "" then
      finish()
      local title, agent, session, status, detail = row:match("^(.*) %((%S+), session_id ([^%s%)]+)%) (%l+)(.*):$")
      if not title then return end
      local background = detail:sub(-#running) == running
      if background then detail = detail:sub(1, -#running - 1) end
      task = { title = title, agent = agent, session = session, status = status,
        cwd = detail:match("^ in (.+)$"), background = background or nil }
      tasks[#tasks + 1] = task
    end
  end
  finish()
  return #tasks > 0 and tasks or nil
end

---@param session Naive.Session Who sends it.
---@param text string
---@return string
function M.write_message(session, text)
  return ("%s%s (session_id %s).\n\n%s"):format(
    from_agent, session.title and line(session.title) or "without a title", session.uuid, text)
end

local icons = { completed = "done", failed = "error", interrupted = "interrupted" }

local function icon(status)
  return conversation.icons[icons[status]] or conversation.icons.saved
end

---The results as Markdown. Several of them need their own headings.
local function body(tasks)
  local parts = {}
  for _, task in ipairs(tasks) do
    local notes = {}
    if #tasks > 1 then
      notes[1] = ("**%s %s** · %s"):format(icon(task.status).text, task.title, conversation.agent(task.agent))
    end
    if task.cwd then notes[#notes + 1] = "`" .. task.cwd .. "`" end
    if task.background then notes[#notes + 1] = "background work still running" end
    parts[#parts + 1] = (#notes > 0 and table.concat(notes, " · ") .. "\n\n" or "") .. task.text
  end
  return table.concat(parts, "\n\n---\n\n")
end

local transcript = naive.transcript

function transcript.prompts.report(text)
  local tasks = M.read(text)
  if not tasks then return end
  local count, titles = { completed = 0, failed = 0, interrupted = 0 }, {}
  for i, task in ipairs(tasks) do
    count[task.status] = (count[task.status] or 0) + 1
    titles[i] = task.title
  end
  return {
    title = table.concat(titles, " · "), text = body(tasks),
    status = count.failed > 0 and "failed" or count.interrupted > 0 and "interrupted" or "completed",
    data = { agents = tasks, failed = count.failed, interrupted = count.interrupted },
  }
end

function transcript.prompts.agent_message(text)
  if text:sub(1, #from_agent) ~= from_agent then return end
  local title, session, message = text:sub(#from_agent + 1):match("^([^\n]*) %(session_id ([^%s%)]+)%)%.\n\n(.*)$")
  if not title then return end
  return { title = title, text = message, data = { agents = { { session = session, title = title } } } }
end

---@param view Naive.TranscriptView
---@param mark Naive.Span
---@param label string
---@param title string
---@param detail string
---@param color Naive.Style
local function row(view, mark, label, title, detail, color)
  local width = naive.str.width
  local spans = { ui.span(view.expanded and "▾ " or "▸ ", "muted"), mark, ui.span(" ") }
  local room = view.width - 3 - width(mark.text)
  if label ~= "" then
    label = naive.str.truncate(label, math.max(0, room))
    spans[#spans + 1] = ui.span(label, "text")
    room = room - width(label)
  end
  if room < width(detail) + 14 then detail = "" end
  title = naive.str.truncate(title, math.max(0, room - (detail ~= "" and width(detail) + 2 or 0)))
  spans[#spans + 1] = ui.span(title, label == "" and "text" or "muted")
  if detail ~= "" then spans[#spans + 1] = ui.span("  " .. detail, color) end
  return { summary = spans }
end

transcript.register("report", function(item, view)
  local tasks, color = item.data.agents, item.status == "completed" and "muted" or "warning"
  if #tasks == 1 then
    return row(view, icon(item.status), "", item.title,
      conversation.agent(tasks[1].agent) .. " · " .. item.status, color)
  end
  local problems = {}
  for _, status in ipairs({ "failed", "interrupted" }) do
    if item.data[status] > 0 then problems[#problems + 1] = item.data[status] .. " " .. status end
  end
  local label = #tasks .. (#problems == 0 and " tasks completed  " or " tasks finished  ")
  return row(view, icon(item.status), label, item.title, table.concat(problems, " · "), color)
end)

transcript.register("agent_message", function(item, view)
  return row(view, ui.span("↳", "info"), "Message from ", item.title, "", "muted")
end)

transcript.formats.report = "markdown"
transcript.formats.agent_message = "markdown"

return M
