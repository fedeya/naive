-- Run with: naive --config examples/theme.lua
local ui = naive.ui
local theme = ui.theme
theme.colors.aqua = "#79e3db"
theme.styles["syntax.keyword"] = { color = "aqua", bold = true }
theme.backgrounds.code = "#162629"
theme.backgrounds.composer = "#243537"

-- Compact messages with a hanging indent for wrapped text.
naive.transcript.blocks.prompt = {
  prefix = ui.span("You  ", "aqua", true),
  margin = 1, padding = 1, before = 1, after = 1,
}
naive.transcript.blocks.message = { margin = 2, before = 1 }

-- Keep the bundled draft, keybindings and submission behavior.
local composer = require("naive.components.composer")
require("naive.defaults").setup {
  composer = function(ctx)
    local input = composer(ctx)
    if not input then return nil end
    ---@cast input +Naive.Input
    input.height = 2
    input.padding, input.top, input.margin_top = 1, 0, 0
    local footer = input.footer
    if footer then
      input.footer = function(width)
        local fields = footer(width)
        return { left = fields.right, right = fields.left }
      end
    end
    return input
  end,
}
