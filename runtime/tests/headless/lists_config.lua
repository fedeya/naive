local ui = naive.ui
local buffer = naive.buffers.get_or_create(naive.resources.create { render = function() end }, "results")
local opts = { buffer = buffer }
local items = {}
for i = 1, 6 do
  items[i] = {
    id = "item" .. i,
    lines = {
      { id = "name", text = "result " .. i, prefix = { ui.span("   ") } },
      { id = "detail", text = "  detail", style = "muted", prefix = { ui.span("   ") } },
    },
  }
end
buffer:replace(items)
naive.keymap.set("n", "c", function()
  naive.g.shortcut = (naive.g.shortcut or 0) + 1
end, opts)
naive.keymap.set("n", "<CR>", function(ctx)
  naive.g.activated = ctx.target.item
end, { buffer = buffer, target = "item" })
naive.keymap.set("x", "gx", function(ctx)
  naive.g.picked = ctx.reader:copy()
end, opts)
naive.keymap.set({ "x", "o" }, "iz", function(ctx)
  local a, b = ctx.document:item_bounds(items[1].id, #items)
  return ctx:range(a, b, "line", "inclusive")
end, opts)
require("naive.defaults").setup {
  sidebar = function()
    return ui.document { key = "results", width = 30, buffer = buffer, activate_on_click = true }
  end,
}
naive.g.remove = function()
  table.remove(items, 1)
  buffer:replace(items)
end
