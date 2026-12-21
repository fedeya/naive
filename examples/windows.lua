-- Run with: naive --config examples/windows.lua
local ui = require("naive.ui")
local transcript = require("naive.components.transcript")

require("naive.defaults").setup {
  sidebar = false,
  ---@param ctx Naive.Context
  ---@return Naive.Node
  transcript = function(ctx)
    if not ctx.session or ctx.width < 60 then return transcript(ctx) end
    local conversation = ctx.session.conversation
    return ui.row {
      ui.window { key = "plan", title = "Plan", resource = conversation, follow = false },
      ui.window { key = "live", title = "Output", resource = conversation, follow = true },
    }
  end,
}
