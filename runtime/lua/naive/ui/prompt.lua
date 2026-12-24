local ui = require("naive.ui")
local tasks = require("naive.task")

return function(prompt)
  return tasks.wait(function(done)
    local text = ""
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
      keys = { i = keys, n = keys },
      on_change = function(value) text = value end,
      on_close = function() done(nil) end,
      render = function(ctx)
        return {
          width = math.min(64, ctx.width), height = 3,
          view = ui.frame {
            ui.field {}, title = " " .. prompt .. " ", style = "accent",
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
