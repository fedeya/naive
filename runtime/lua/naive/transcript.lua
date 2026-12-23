local ui = require("naive.ui")
---@type table<string, Naive.TranscriptRenderer>
local renderers = {}

---@param kind string
---@param render Naive.TranscriptRenderer
---@return Naive.TranscriptRenderer?
local function register(kind, render)
  assert(type(kind) == "string" and kind ~= "" and kind ~= "message", "expected a tool kind")
  assert(type(render) == "function", "expected a transcript renderer")
  local previous = renderers[kind]
  renderers[kind] = render
  return previous
end

---@type table<Naive.ItemStatus, Naive.Style>
local colors = {
  running = "info", completed = "muted", failed = "removed",
  declined = "warning", interrupted = "warning",
}

---@type Naive.TranscriptRenderer
local function tool(item, view)
  local color = colors[item.status]
  local data = type(item.data) == "table" and item.data or {}
  local label, title = item.title:match("^(%S+  +)(.*)$")
  label, title = label or "", title or item.title
  local command = view.expanded and type(data.command) == "string"
  if command then title = data.command end
  title = title:gsub("%c", " ")

  local status = item.status == "completed" and "" or item.status
  if type(data.exit_code) == "number" and data.exit_code ~= 0 then
    status = "exit " .. data.exit_code
  end
  local duration = ""
  if type(data.duration_ms) == "number" and data.duration_ms >= 0 then
    local ms = data.duration_ms
    duration = ms < 1000 and ("%dms"):format(ms) or ("%.1fs"):format(ms / 1000)
  end
  local width = naive.str.width
  local room = view.width - 2
  if room < width(label) + width(status) + 6 then label = "" end
  room = room - width(label)
  if room < width(duration) + width(status) + 12 then duration = "" end
  local suffix = duration
  if status ~= "" then suffix = suffix == "" and status or suffix .. " · " .. status end
  local available = room - (suffix == "" and 0 or width(suffix) + 2)
  title = naive.str.truncate(title, math.max(0, available), label:match("^Read ") and not command and "start" or nil)
  local line = { ui.span(view.expanded and "▾ " or "▸ ", color) }
  if label ~= "" then line[#line + 1] = ui.span(label, "info", true) end
  if command and title ~= "" then
    for _, span in ipairs(ui.code(title, "sh", width(title))[1]) do line[#line + 1] = span end
  else
    line[#line + 1] = ui.span(title, view.expanded and "text" or "muted")
  end
  if suffix ~= "" then
    local gap = math.max(0, room - width(title) - width(suffix))
    line[#line + 1] = ui.span(string.rep(" ", gap) .. suffix, color)
  end
  return { summary = line }
end

register("command", tool)
register("tool", tool)
register("edit", tool)
register("thinking", function(item, view)
  local title = item.status == "interrupted" and "Thinking interrupted" or item.title
  local icon = item.foldable and (view.expanded and "▾ " or "▸ ") or "· "
  return { summary = { ui.span(icon .. title, "muted") } }
end)

-- How to display the text of each kind. The others show it unchanged.
---@type table<string, Naive.TextFormat>
local formats = { message = "markdown", thinking = "markdown", edit = "diff" }

-- Choose a native formatter using metadata alone, even for very large logs.
---@type table<string, Naive.BodyRenderer>
local bodies = {}

---@param path string?
local function code(path)
  return { format = "code", language = type(path) == "string" and path:match("%.([%w]+)$") or "" }
end

function bodies.command(item)
  if formats.command then return nil end
  local data = type(item.data) == "table" and item.data or {}
  local actions = data.actions
  local action = type(actions) == "table" and #actions == 1 and actions[1]
  if type(action) == "table" then
    if action.type == "read" then return code(action.path or action.name) end
    if action.type == "search" then return { format = "search" } end
  end
  return { format = "shell" }
end

function bodies.tool(item)
  if formats.tool then return nil end
  local data = type(item.data) == "table" and item.data or {}
  if data.tool == "Read" then return code((data.input or {}).file_path) end
  if data.tool == "Grep" then return { format = "search" } end
end

-- Adjacent gaps collapse to the larger of the two.
local blocks = {
  prompt = {
    background = "prompt", prefix = ui.span("› ", "muted", true),
    margin = 1, padding = 1, top = 1, bottom = 1, before = 1, after = 1,
  },
  message = { margin = 2, before = 1, after = 1 },
}

-- Keep the spinner to one cell so narrow splits have room for the stop action.
---@type Naive.Line[]
local frames = {}
for i, dot in ipairs({ "⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏" }) do
  frames[i] = { ui.span(dot, "accent") }
end

return {
  register = register, renderers = renderers, formats = formats, bodies = bodies,
  blocks = blocks, gutter = 2,
  spinner = { interval = 90, frames = frames },
}
