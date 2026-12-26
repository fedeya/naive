-- scripts/preview --config examples/inbox.lua replay examples/preview.json
-- scripts/preview --config examples/inbox.lua keys '<Esc><leader>D'
local ui, map = require("naive.ui"), naive.keymap.set
local inbox = naive.resources.create {
  title = "Decisions",
  render = function(win)
    local list = win.primary.key == "list"
    local hint = list and " Enter details   r refresh   za fold   s split   m maximize   q close" or " q close"
    if list and win.width < #hint then hint = " Enter open   s split   m zoom   q quit" end
    if win.width < #hint then hint = list and " Enter open   q quit" or " q close" end
    if win.width < #hint then hint = " q close" end
    return ui.column {
      ui.text({ { ui.span(list and " DECISIONS" or " DECISION DETAIL", "info", true) } }, { height = 1 }),
      ui.document { key = "body", buffer = win.primary },
      ui.text({ { ui.span(hint, "muted") } }, { height = 1 }),
    }
  end,
}
local list = naive.buffers.get_or_create(inbox, "list")
local items, details = {}, {}
local function line(id, text, style) return { id = id, text = " " .. text, style = style } end
local function close(ctx) naive.windows.close(ctx.window.id) end
local function add(id, title, summary, body)
  local heading = line("title", title, "accent")
  items[#items + 1] = { id = id, lines = { heading, line("summary", summary) } }
  local detail = naive.buffers.get_or_create(inbox, "detail/" .. id)
  detail:replace { { id = id, lines = { heading, line("body", body) } } }
  details[id] = detail
  map("n", "q", close, { buffer = detail })
end
add("d7", "Keep the export?", "Two reports still read the legacy format every night.", "Keep it until both reports migrate.")
add("d9", "Archive the sample?", "No active readers.", "The tutorial generates its own sample.")
add("d12", "Ship the parser?", "The new tests cover nested sections and wide characters.", "Wait for the benchmark results.")
add("d14", "Change the default theme?", "The contrast review is complete.", "Try the light palette in staging.")
add("d18", "Publish the guide?", "The screenshots need a final check.", "Check the narrow layout first.")
list:replace(items)

local function open() naive.windows.open(list, { float = true }) end
naive.commands.add("decisions", open)
map("n", "<leader>D", open, { desc = "Open decisions" })
map("n", "<CR>", function(ctx)
  naive.windows.open(details[ctx.target.item], { split = "right" })
end, { buffer = list, target = "item" })
map("n", "r", function()
  table.insert(items, 1, table.remove(items))
  list:replace(items)
end, { buffer = list })
map("n", "q", close, { buffer = list })
for key, opts in pairs { s = { split = "right" }, m = { maximized = true }, gf = { float = true } } do
  map({ "n", "x" }, key, function(ctx) naive.windows.place(ctx.window.id, opts) end, { buffer = list })
end
