local ui = naive.ui
naive.colorscheme("naive", {
  overrides = {
    aqua = { fg = "#79e3db" },
    ["syntax.keyword"] = { link = "aqua", bold = true },
    code = { bg = "#162629" },
    composer = { bg = "#243537" },
  },
})

naive.transcript.blocks.prompt = {
  prefix = ui.span("You  ", "aqua", true),
  margin = 1, padding = 1, before = 1, after = 1,
}

local composer = require("naive.components.composer")
require("naive.defaults").setup {
  composer = function(ctx)
    local input = composer(ctx)
    if not input then return nil end
    input.padding, input.top, input.margin_top = 1, 0, 0
    local footer = input[1][2].text
    input[1][2] = ui.text(function(width)
      local lines = footer(width)
      if not lines[1][1].text:find("%S") then table.remove(lines[1], 1) end
      return lines
    end, { height = 1 })
    return input
  end,
}
