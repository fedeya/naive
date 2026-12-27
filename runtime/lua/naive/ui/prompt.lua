local ui = require("naive.ui")
local tasks = require("naive.task")

return function(prompt, initial)
  return tasks.wait(function(done)
    local text = initial or ""
    local function submit()
      ui.close()
      done(text)
    end
    local function cancel()
      ui.close()
      done(nil)
    end
    local keys = { ["<CR>"] = submit, ["<C-c>"] = cancel, ["<Esc>"] = cancel }
    local spec = {
      text = text,
      keys = { i = keys, n = keys },
      on_change = function(value) text = value end,
      on_close = function() done(nil) end,
      render = function(ctx)
        local columns, roomy = math.max(3, math.min(72, ui.cells(0.64, ctx.width))), ctx.height >= 14
        return {
          width = columns, height = roomy and 5 or 3,
          view = ui.card {
            width = columns, title = prompt, inset = true,
            hints = { { "Enter", "accept" }, { "Esc", "cancel" } },
            ui.column { ui.text("", { height = roomy and 1 or 0 }), ui.field { height = 1 }, ui.text("") },
          },
        }
      end,
    }
    ui.float(spec)
    return function()
      if ui.is_open(spec) then ui.close() end
    end
  end)
end
