local ui = naive.ui
local original = ui.root()
local transcript = require("naive.components.transcript")
local header = require("naive.components.header")
local statusline = require("naive.components.statusline")
local composer = require("naive.components.composer")
local show_board = true

naive.keymap.set("n", "<leader>b", function()
  show_board = not show_board
end, { desc = "toggle board" })

local board = naive.resources.create {
  title = "Board",
  render = function(win)
    return ui.document { key = "body", buffer = win.primary }
  end,
}

local lanes = {}
for _, name in ipairs { "Attention", "Running", "Other" } do
  local buffer = naive.buffers.get_or_create(board, name)
  lanes[name] = buffer
  naive.keymap.set("n", "<CR>", function(ctx)
    naive.sessions.focus(tonumber(ctx.target.item))
  end, { buffer = buffer, target = "item" })
end

local function lane(name, sessions)
  local buffer = lanes[name]
  local items = {}
  for i, s in ipairs(sessions) do
    items[i] = {
      id = tostring(s.id),
      lines = {
        {
          id = "title",
          text = s.title or s.preview or "New session",
          prefix = { ui.span(s.active and "› " or "  ") },
        },
        { id = "detail", spans = { ui.span("  " .. s.project .. " · " .. s.status, "muted") } },
      },
    }
  end
  local function prepare()
    buffer:replace(items)
  end
  return ui.column {
    ui.text(("  %s  %d"):format(name, #sessions), { height = 1 }),
    ui.document { key = name, buffer = buffer, prepare = prepare, cursorline = true, activate_on_click = true },
  }
end

ui.root(function(ctx)
  if not ctx.active or not show_board or ctx.width < 72 or ctx.height < 14 then
    return original(ctx)
  end
  ---@type Naive.Session[], Naive.Session[], Naive.Session[]
  local attention, running, other = {}, {}, {}
  for _, s in ipairs(ctx.sessions) do
    local items = other
    if s.status == "needs_input" or s.status == "error" then
      items = attention
    elseif s.status == "working" or s.status == "sending" then
      items = running
    end
    items[#items + 1] = s
  end
  return ui.column {
    header(ctx),
    ui.row {
      height = 0.38,
      lane("Attention", attention),
      lane("Running", running),
      lane("Other", other),
    },
    transcript(ctx),
    composer(ctx),
    statusline(ctx),
  }
end)
