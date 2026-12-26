-- Show what other agents wrote as one row for each of them.
local ui = require("naive.ui")
local conversation = require("naive.conversation")

local icons = { completed = "done", failed = "error", interrupted = "interrupted" }

---@param room integer
---@param mark Naive.Span
---@param title string
---@param detail string
---@param color Naive.Style
local function summary(room, mark, title, detail, color)
  local width = naive.str.width
  room = room - width(mark.text) - 1
  if room < width(detail) + 14 then
    detail = ""
  end
  if detail ~= "" then
    detail = "  " .. detail
  end
  return {
    mark,
    ui.span(" "),
    ui.span(naive.str.truncate(title, math.max(0, room - width(detail))), "text"),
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
        key = tostring(i),
        summary = summary(room, mark, title, detail, color),
        children = { ui.text(body, { key = i .. ":text", format = "markdown", guide = "muted" }) },
      }
    end
    return blocks
  end
end

local origins = naive.transcript.origins

origins["naive.results"] = rows(function(agent, quote)
  local notes = {}
  if agent.cwd then
    notes[1] = "`" .. agent.cwd .. "`"
  end
  if agent.background then
    notes[#notes + 1] = "background work still running"
  end
  local body = quote:gsub("^> ?", ""):gsub("\n> ?", "\n")
  if #notes > 0 then
    body = table.concat(notes, " · ") .. "\n\n" .. body
  end
  return conversation.icons[icons[agent.status]] or conversation.icons.saved,
    agent.title,
    conversation.agent(agent.agent) .. " · " .. agent.status,
    agent.status == "completed" and "muted" or "warning",
    body
end)

origins["naive.messages"] = rows(function(agent, message)
  return ui.span("↳", "info"), "Message from " .. agent.title, "", "muted", message
end)
