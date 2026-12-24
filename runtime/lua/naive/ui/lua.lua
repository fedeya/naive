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
      local columns = math.max(3, math.min(96, ctx.width - 2))
      local rows = 0
      for line in (text .. "\n"):gmatch("(.-)\n") do
        rows = rows + math.max(1, math.ceil(naive.str.width(line) / (columns - 2)))
        if rows >= 26 then break end
      end
      return {
        width = columns,
        height = math.max(3, math.min(28, ctx.height - 2, rows + 2)),
        view = ui.frame {
          ui.text(text, { wrap = true, offset = offset, on_scroll = move, on_click = close }),
          title = failed and " Lua error " or " Lua output ",
          style = failed and "removed" or "info",
          footer = " j/k scroll   Esc " .. (back and "back " or "close "),
        },
      }
    end,
  }
end

-- The active line is a standard editable field. Keep the other lines in
-- this UI state, separate from session drafts and their persistence.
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
      local height = math.max(5, math.min(24, ctx.height - 2))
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
        width = math.max(3, math.min(96, ctx.width - 2)), height = height,
        view = ui.frame {
          ui.column(body), title = " Lua scratch ",
          status = anchor and (" Lines %d–%d "):format(first, last) or " All lines ",
          footer = " ^R run   ^V select   ↑↓ move   Enter add   ^D delete   Esc close ",
          style = "accent",
        },
      }
    end,
  }
  show()
end

return M
