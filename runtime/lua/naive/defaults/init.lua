local ui = require("naive.ui")
local layout = require("naive.defaults.layout")
local M = {}

function M.setup(opts)
  opts = opts or {}
  local components = {}
  for _, name in ipairs({ "header", "sidebar", "transcript", "requests", "composer", "statusline" }) do
    local component = opts[name]
    if component == nil then component = require("naive.components." .. name) end
    assert(component == false or type(component) == "function",
      name .. " must be a function or false")
    components[name] = component
  end
  ui.root(function(ctx) return layout(ctx, components) end)
end

return M
