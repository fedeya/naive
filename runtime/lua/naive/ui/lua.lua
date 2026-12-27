local ui = require("naive.ui")
local M = {}

function M.output(text, failed, back)
  local offset = 0
  local function move(step) offset = math.min(65535, math.max(0, offset + step)) end
  local function down() move(1) end
  local function up() move(-1) end
  local close = back or ui.close
  ui.float {
    mode = "normal",
    keys = { n = {
      ["<Esc>"] = close, q = close, ["<CR>"] = close,
      j = down, k = up, ["<Down>"] = down, ["<Up>"] = up,
      gg = function() offset = 0 end,
    } },
    render = function(ctx)
      local columns = math.max(3, ui.cells(0.9, ctx.width))
      local limit = math.max(3, ui.cells(0.9, ctx.height))
      local gap = ctx.height >= 14 and 1 or 0
      local chrome = 2 + 2 * gap
      local rows = 0
      for line in (text .. "\n"):gmatch("(.-)\n") do
        rows = rows + math.max(1, math.ceil(naive.str.width(line) / math.max(1, columns - 4)))
        if rows >= limit - chrome then break end
      end
      return {
        width = columns,
        height = math.min(limit, rows + chrome),
        view = ui.card {
          width = columns, inset = true,
          title = failed and { ui.span("Lua error", "removed", true) } or "Lua output",
          hints = { { "j/k", "scroll" }, { "Esc", back and "back" or "close" } },
          ui.column {
            ui.text("", { height = gap }),
            ui.text(text, { wrap = true, offset = offset, on_scroll = move, on_click = close }),
            ui.text("", { height = gap }),
          },
        },
      }
    end,
  }
end

local lines, current, anchor = { "" }, 1, nil
function M.scratch(execute)
  local spec
  local function show()
    spec.text = lines[current]
    ui.float(spec)
  end
  local function move(delta)
    current = math.min(#lines, math.max(1, current + delta))
    show()
  end
  local function insert()
    anchor = nil
    table.insert(lines, current + 1, "")
    move(1)
  end
  local function delete()
    anchor = nil
    table.remove(lines, current)
    if #lines == 0 then lines[1] = "" end
    move(0)
  end
  local function range()
    if not anchor then return 1, #lines end
    return math.min(anchor, current), math.max(anchor, current)
  end
  local function run()
    local first, last = range()
    execute(table.concat(lines, "\n", first, last), nil, show)
  end
  spec = {
    on_change = function(text) lines[current] = text end,
    keys = { i = {
      ["<Esc>"] = ui.close, ["<C-c>"] = ui.close,
      ["<Up>"] = function() move(-1) end, ["<Down>"] = function() move(1) end,
      ["<CR>"] = insert, ["<C-d>"] = delete, ["<C-r>"] = run,
      ["<C-v>"] = function() anchor = not anchor and current or nil end,
    } },
    render = function(ctx)
      local columns = math.max(3, ui.cells(0.9, ctx.width))
      local height = math.max(5, ui.cells(0.8, ctx.height))
      local page = height - 2
      local top = math.max(1, math.min(current - page // 2, #lines - page + 1))
      local first, last = range()
      local body = {}
      for i = top, math.min(#lines, top + page - 1) do
        local marked = anchor and i >= first and i <= last
        body[#body + 1] = ui.row {
          ui.text({ { ui.span(("%3d "):format(i), marked and "accent" or "muted", i == current) } }, { width = 4 }),
          i == current and ui.field { placeholder = "Lua…" } or ui.text(lines[i]),
          height = 1,
        }
      end
      return {
        width = columns, height = height,
        view = ui.card {
          width = columns, title = "Lua scratch",
          status = anchor and ("Lines %d–%d"):format(first, last) or "All lines",
          hints = {
            { "^R", "run" }, { "^V", "select" }, { "↑↓", "move" }, { "Enter", "add" }, { "^D", "delete" },
            { "Esc", "close" },
          },
          ui.column(body),
        },
      }
    end,
  }
  show()
end

return M
