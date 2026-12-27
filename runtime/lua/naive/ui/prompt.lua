local ui = require("naive.ui")
local tasks = require("naive.task")

---@param prompt string
---@param initial? string
---@param opts? Naive.PromptOptions
---@return string?
return function(prompt, initial, opts)
  opts = opts or {}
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
      on_change = function(value)
        text = value
        if opts.on_change then opts.on_change(value) end
      end,
      on_close = function() done(nil) end,
      render = function(ctx)
        if opts.view then return opts.view(ctx, ui.field {}) end
        return ui.card.float(ctx, {
          width = math.min(72, ui.cells(0.64, ctx.width)), rows = 1, title = prompt, inset = true,
          hints = { { "Enter", "accept" }, { "Esc", "cancel" } },
          ui.field {},
        })
      end,
    }
    ui.float(spec)
    return function()
      if ui.is_open(spec) then ui.close() end
    end
  end)
end
