local ui = require("naive.ui")
local M = {}

function M.new()
  naive.terminals.open { window = true }
end
function M.right()
  naive.terminals.open { split = "right", fresh = true }
end
function M.down()
  naive.terminals.open { split = "down", fresh = true }
end

function M.rename(opts)
  local name = ""
  ui.float {
    on_change = function(text)
      name = text
    end,
    keys = {
      i = {
        ["<Esc>"] = ui.close,
        ["<C-c>"] = ui.close,
        ["<CR>"] = function()
          ui.close()
          naive.tabs.rename(name, opts)
        end,
      },
    },
    render = function(ctx)
      return ui.card.float(ctx, {
        width = 0.48,
        rows = 1,
        title = "Rename tab",
        inset = true,
        hints = { { "Enter", "rename" }, { "Esc", "cancel" } },
        ui.field { placeholder = "Leave empty for automatic title" },
      })
    end,
  }
end

return M
