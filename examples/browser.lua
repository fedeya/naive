-- Run with: naive --config examples/browser.lua
local ui = require("naive.ui")
local workspace = ui.root()
local query = ""

---@param ctx Naive.Context
---@return Naive.Node
local function browser(ctx)
  ---@type Naive.Session[]
  local matches = {}
  for _, s in ipairs(ctx.sessions) do
    local text = s.project .. " " .. (s.title or s.preview or "")
    if naive.str.lower(text):find(naive.str.lower(query), 1, true) then
      matches[#matches + 1] = s
    end
  end

  return ui.column {
    ui.input {
      key = "query", height = 1, title = "Press i to search", initial = query,
      on_submit = function(value) query = value end,
    },
    ui.list {
      key = "results", heading = ("  Matches  %d"):format(#matches),
      items = matches, active = ctx.active,
      ---@param s Naive.Session
      ---@param state Naive.RowState
      ---@return string
      render = function(s, state)
        local mark = state.selected and "▸ " or "  "
        return mark .. s.project .. "  " .. (s.title or s.preview or "New session")
      end,
      ---@param s Naive.Session
      on_activate = function(s)
        naive.sessions.focus(s.id)
        ui.root(workspace)
      end,
    },
    ui.text("  Enter filter or open    Ctrl-j results    Ctrl-k search    Esc then Space b back", { height = 1 }),
  }
end

naive.keymap.set("n", "<leader>b", function()
  ui.root(ui.root() == browser and workspace or browser)
end, { desc = "session browser" })
