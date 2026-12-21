-- Run with: naive --config examples/board.lua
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

---@param name string
---@param items Naive.Session[]
---@param active Naive.SessionId
---@return Naive.Node
local function lane(name, items, active)
  return ui.list {
    key = name,
    heading = ("  %s  %d"):format(name, #items),
    items = items,
    active = active,
    row_height = 2,
    ---@param s Naive.Session
    ---@param state Naive.RowState
    ---@return Naive.Line[]
    render = function(s, state)
      local mark = state.selected and "▸ " or s.active and "› " or "  "
      return {
        mark .. (s.title or s.preview or "New session"),
        { ui.span("  " .. s.project .. " · " .. s.status, "muted") },
      }
    end,
    ---@param s Naive.Session
    on_activate = function(s) naive.sessions.focus(s.id) end,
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
      height = math.min(9, (ctx.height - 2) // 2),
      lane("Attention", attention, ctx.active),
      lane("Running", running, ctx.active),
      lane("Other", other, ctx.active),
    },
    transcript(ctx),
    composer(ctx),
    statusline(ctx),
  }
end)
