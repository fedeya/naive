-- Run with: naive --config examples/run.lua
-- Space x asks for a command and follows its output in the same dialog.
local ui = require("naive.ui")

local function open()
  local command = ""
  ---@type string[], Naive.Process?, string
  local lines, process, status = {}, nil, "Enter run"

  local function run()
    if process or command == "" then return end
    lines, status = {}, "running"
    ---@param more string[]
    local function append(more)
      for _, line in ipairs(more) do lines[#lines + 1] = line end
      ui.redraw()
    end
    process = naive.system({ "sh", "-c", command }, {
      on_stdout = append, on_stderr = append,
    }, function(result)
      process = nil
      status = result.error or result.code and "exit " .. result.code or "stopped"
      ui.redraw()
    end)
  end

  local function stop()
    if process then process:kill() else naive.ui.close() end
  end

  naive.ui.float({
    keys = {
      i = { ["<CR>"] = run, ["<C-c>"] = stop },
      n = { ["<CR>"] = run, ["<C-c>"] = stop, q = naive.ui.close },
    },
    on_change = function(text) command = text end,
    render = function(ctx)
      local height = math.max(5, ui.cells(0.7, ctx.height))
      local first = math.max(1, #lines - (height - 4) + 1)
      return {
        width = 0.9, height = height,
        view = ui.frame {
          ui.column {
            ui.row { ui.text(" $ ", { width = 3 }), ui.field { placeholder = "Command…" }, height = 1 },
            ui.rule(),
            ui.text(table.concat(lines, "\n", first)),
          },
          title = " Run ", status = " " .. status .. " ",
          footer = process and " Ctrl-c stop " or " Esc Esc close ",
          style = "accent",
        },
      }
    end,
  })
end

naive.keymap.set("n", "<leader>x", open, { desc = "run a command" })
