local ui = require("naive.ui")
local layout = require("naive.defaults.layout")
local M = {}
require("naive.handoff")

---@param opts? Naive.Components
function M.setup(opts)
  opts = opts or {}
  ---@type Naive.Components
  local components = {}
  for _, name in ipairs({ "header", "sidebar", "tabs", "transcript", "requests", "composer", "statusline", "which_key", "activity" }) do
    local component = opts[name]
    if component == nil and name == "header" then component = false end
    if component == nil then component = require("naive.components." .. name) end
    assert(component == false or type(component) == "function",
      name .. " must be a function or false")
    components[name] = component
  end
  naive.transcript.footer = components.activity or nil
  ui.key_preview = components.which_key or nil
  ui.root(function(ctx) return layout(ctx, components) end)
  ui.terminal_tab = function(ctx, window) return layout(ctx, components, window) end
end

return M
