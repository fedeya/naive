local t = require("test")
local ran
local remove = naive.keymap.group("<C-w>", "Panes")
naive.keymap.del("n", "<leader>n")
naive.commands.add("mine", function()
  ran = true
end, "My action")
naive.keymap.set("n", "H", "<Cmd>mine<CR>")
naive.commands.add("myzoom", naive.windows.zoom, "My zoom")

t.it("applies automatic defaults before user maps, groups and command labels", function(app)
  t.eq("Panes", naive.keymap.groups()["<C-w>"])
  remove()
  t.eq("Windows", naive.keymap.groups()["<C-w>"])
  t.eq("Toggle zoom", naive.commands.description(naive.windows.zoom))
  local ok, reason = pcall(app.feed, app, "<leader>n")
  assert(not ok and tostring(reason):find("unknown mapping: <leader>n", 1, true))
  t.eq(nil, app:dialog())
  app:feed("H")
  assert(ran)
end)

t.it("lists default manifest modules and tracks plugin activation", function()
  local names, has = naive.defaults.list(), {}
  for _, name in ipairs(names) do
    has[name] = true
  end
  assert(has["naive.sounds"] and has["naive.recap"])
  assert(require("naive.sounds").is_enabled())
  assert(require("naive.recap").is_enabled())
end)
