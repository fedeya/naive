if naive.role == "daemon" then return { setup = function() end } end

local ui = require("naive.ui")
local layout = require("naive.defaults.layout")
local M = {}
local remove_hints
naive.on_daemon(function() require("naive.defaults.daemon") end)
require("naive.handoff")
require("naive.moves")
require("naive.recap")
require("naive.suggestions")
require("naive.reports")
require("naive.scheduled_prompts")
require("naive.notifications")
require("naive.clipboard")
require("naive.jumplist")
require("naive.diff")
require("naive.mermaid")
require("naive.defaults.panel_tools")

---@param opts? Naive.Components
function M.setup(opts)
  opts = opts or {}
  assert(opts.leader == nil or type(opts.leader) == "boolean", "leader must be a boolean")
  if opts.leader ~= nil then require("naive.defaults.keymaps").set_leader(opts.leader) end
  ---@type Naive.Components
  local components = {}
  for _, name in ipairs({ "header", "sidebar", "settled", "tabs", "transcript", "queued", "requests", "composer", "statusline", "which_key", "activity" }) do
    local component = opts[name]
    if component == nil and name == "header" then component = false end
    if component == nil then component = require("naive.components." .. name) end
    assert(component == false or type(component) == "function",
      name .. " must be a function or false")
    components[name] = component
  end
  assert(opts.conversation == nil or type(opts.conversation) == "function", "conversation must be a function")
  components.conversation = opts.conversation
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
  naive.tabs.install(function(ctx) return layout(ctx, components) end,
    function(ctx, window) return layout(ctx, components, window) end)
end

return M
