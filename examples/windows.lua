-- Run with: naive --config examples/windows.lua
local ui = require("naive.ui")
local transcript = require("naive.components.transcript")

require("naive.defaults").setup {
  sidebar = false,
  ---@param ctx Naive.Context
  ---@param render Naive.WindowRenderer
  ---@return Naive.Node
  transcript = function(ctx, render)
    if not ctx.session or ctx.width < 60 then return transcript(ctx, render) end
    local key, conversation = naive.tabs.workspace(ctx)
    return ui.row {
      ui.windows { key = key .. ":plan", title = "Plan", resource = conversation, follow = false },
      ui.windows { key = key, title = "Output", resource = conversation, follow = true, render = render },
    }
  end,
}
