local ui = naive.ui
naive.keymap.set("x", "gx", function()
  local ids = {}
  for _, item in ipairs(ui.selection().items) do ids[#ids + 1] = item.id end
  naive.g.picked = table.concat(ids, " ")
end, { scope = "list" })
naive.keymap.set({ "x", "o" }, "iz", function(ctx) return 1, ctx.size end, { scope = "list" })

local items = {}
for i = 1, 6 do items[i] = { id = "item" .. i, name = "result " .. i } end
require("naive.defaults").setup {
  sidebar = function()
    return ui.list {
      key = "results", title = "Results", items = items, width = 30, row_height = 2,
      keys = { c = function() naive.g.shortcut = (naive.g.shortcut or 0) + 1 end },
      render = function(item, state)
        naive.g.marked = state.marked or naive.g.marked
        return { "   " .. item.name .. "  ", { ui.span("     detail", "muted"), background = "diff.added" } }
      end,
      on_activate = function(item) naive.g.activated = item.id end,
    }
  end,
}
naive.g.remove = function() table.remove(items, 1) end
