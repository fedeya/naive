local ui = require("naive.ui")
local M = {}

function M.new() naive.terminals.open({ window = true }) end
function M.right() naive.terminals.open({ split = "right", fresh = true }) end
function M.down() naive.terminals.open({ split = "down", fresh = true }) end

function M.rename()
  local name = ""
  ui.float {
    on_change = function(text) name = text end,
    keys = { i = {
      ["<Esc>"] = ui.close, ["<C-c>"] = ui.close,
      ["<CR>"] = function()
        ui.close()
        naive.tabs.rename(name)
      end,
    } },
    render = function(ctx)
      return {
        width = math.min(ctx.width - 2, 48), height = 3,
        view = ui.frame {
          ui.field { placeholder = "Leave empty for automatic title" },
          title = { ui.span(" Rename tab ", "info", true) },
        },
      }
    end,
  }
end

return M
