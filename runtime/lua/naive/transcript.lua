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
  running = "info", completed = "muted", failed = "warning",
  declined = "warning", interrupted = "warning",
}

---@type Naive.TranscriptRenderer
local function tool(item, view)
  local color = colors[item.status]
  local data = item.data or {}
  local title = item.title
  if view.expanded and type(data.command) == "string" then title = data.command end
  local suffix = item.status == "completed" and "" or " · " .. item.status
  if type(data.exit_code) == "number" and data.exit_code ~= 0 then
    suffix = suffix .. " · exit " .. data.exit_code
  end
  return { summary = {
    ui.span(view.expanded and "▾ " or "▸ ", color),
    ui.span(title, color),
    ui.span(suffix, color),
  } }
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

-- Adjacent gaps collapse to the larger of the two.
local blocks = {
  prompt = {
    background = "prompt", prefix = ui.span("› ", "muted", true),
    margin = 1, padding = 1, top = 1, bottom = 1, before = 1, after = 1,
  },
  message = { margin = 2, before = 1, after = 1 },
}

-- One cell beside the interrupt action, even on narrow splits.
---@type Naive.Line[]
local frames = {}
for i, dot in ipairs({ "⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏" }) do
  frames[i] = { ui.span(dot, "accent") }
end

return {
  register = register, renderers = renderers, formats = formats,
  blocks = blocks, gutter = 2,
  spinner = { interval = 90, frames = frames },
}
