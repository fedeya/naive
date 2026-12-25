local ui = require("naive.ui")
local layout = require("naive.defaults.layout")
local M = {}
local remove_hints
-- The rows of a conversation that belong to no single component.
local prompt = ui.slot("conversation.prompt")
prompt:add("queued", require("naive.components.queued"), { order = 30 })
prompt:add("requests", require("naive.components.requests"), { order = 40 })
ui.slot("conversation.heading"):add("subagents", require("naive.subagents").header)
require("naive.recap")
require("naive.handoff")
require("naive.idle")
require("naive.titles")
require("naive.notifications")
require("naive.clipboard")

---@param opts? Naive.Components
function M.setup(opts)
  opts = opts or {}
  ---@type Naive.Components
  local components = {}
  for _, name in ipairs({ "queued", "requests" }) do
    assert(opts[name] == nil, name .. ' is now an entry of naive.ui.slot("conversation.prompt")')
  end
  for _, name in ipairs({ "header", "sidebar", "tabs", "transcript", "composer", "statusline", "which_key", "activity" }) do
    local component = opts[name]
    if component == nil and name == "header" then component = false end
    if component == nil then component = require("naive.components." .. name) end
    assert(component == false or type(component) == "function",
      name .. " must be a function or false")
    components[name] = component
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
end

return M
