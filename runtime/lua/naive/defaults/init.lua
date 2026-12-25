local ui = require("naive.ui")
local layout = require("naive.defaults.layout")
local M = {}
local remove_hints
require("naive.handoff")
require("naive.notifications")

---@param opts? Naive.Components
function M.setup(opts)
  opts = opts or {}
  ---@type Naive.Components
  local components = {}
  for _, name in ipairs({ "header", "sidebar", "tabs", "transcript", "queued", "requests", "composer", "statusline", "which_key", "activity" }) do
    local component = opts[name]
    if component == nil and name == "header" then component = false end
    if component == nil then component = require("naive.components." .. name) end
    assert(component == false or type(component) == "function",
      name .. " must be a function or false")
    components[name] = component
  end
  if opts.agent_status == nil and opts.statusline == nil then
    components.agent_status = function(ctx) return components.statusline(ctx, "agent") end
  else
    components.agent_status = opts.agent_status
  end
  naive.transcript.footer = components.activity or nil
  if remove_hints then remove_hints() remove_hints = nil end
  local hints = components.which_key
  if hints then
    remove_hints = ui.float {
      focusable = false,
      render = function(ctx)
        if ctx.keys then return hints(ctx.keys) end
      end,
    }
  end
  ui.root(function(ctx) return layout(ctx, components) end)
  ui.window_tab = function(ctx, window) return layout(ctx, components, window) end
  ui.terminal_tab = function(ctx, window) return ui.window_tab(ctx, window) end
end

return M
