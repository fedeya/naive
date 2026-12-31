local ui = require("naive.ui")

local M = {}

local resources, windows = naive.resources, naive.windows
function M.active(view)
  return windows.visible(view.id) and resources.states(view.resource)[view.id] == view
end

function M.link(label, style, action)
  local part = ui.span(label, style, true)
  part.on_click = action
  return part
end

function M.bar(view, line, key)
  return ui.text({ line }, { key = key, height = 1, dim_with = view.reader })
end

return M
