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
      local columns, roomy = math.max(3, ui.cells(0.48, ctx.width)), ctx.height >= 14
      return {
        width = columns, height = roomy and 5 or 3,
        view = ui.card {
          width = columns, title = "Rename tab", inset = true,
          hints = { { "Enter", "rename" }, { "Esc", "cancel" } },
          ui.column {
            ui.text("", { height = roomy and 1 or 0 }),
            ui.field { placeholder = "Leave empty for automatic title", height = 1 },
            ui.text(""),
          },
        },
      }
    end,
  }
end

return M
