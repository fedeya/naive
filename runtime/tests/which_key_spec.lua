local t = require("test")
local map = naive.keymap.set
naive.g.mapleader = ","
naive.g.prefix = "<C-g>"
naive.keymap.del("n", "<leader>n", { default = true })
map("n", "<leader>p", function() end, { desc = "Pin session" })
map("n", "<leader>g界", function() end, { desc = "Open board" })
map("n", "<leader>gi", function() end, { desc = "Open issues" })
naive.g.which_key_groups["<leader>g"] = "GitHub"
local function switch() end
map("n", "<prefix>gi", switch, { desc = "Switch workspace" })
naive.g.which_key_groups["<prefix>g"] = "Global"
naive.keymap.del("n", "<prefix>wx", { default = true })
map("n", "gk", require("naive.pickers").requests)
map("n", "<leader>wv", function() end, { desc = "My split" })
naive.keymap.del("n", "<leader>ws", { default = true })

t.it("shows the current mappings one prefix at a time", function(app)
  local root = app:key_preview(",")
  t.eq(",", root.title)
  assert(root.text:find("Pin session"))
  assert(not root.text:find("New session") and not root.text:find("Switch project"))
  local _, groups = root.text:gsub("%+ GitHub", "")
  t.eq(1, groups)
  assert(root.text:find("%+ Windows") and not root.text:find("My split"))
  local windows = app:key_preview(",w")
  t.eq(", w · Windows", windows.title)
  assert(windows.text:find("My split") and not windows.text:find("Split down"))
  local global = app:key_preview(",w", true)
  t.eq("Ctrl-g w · Windows", global.title)
  assert(global.text:find("Split down") and global.text:find("Split right"))
  assert(windows.text:find("Swap windows") and not global.text:find("Swap windows"))
  local group = app:key_preview(",g", true)
  t.eq("Ctrl-g g · Global", group.title)
  assert(group.text:find("Switch workspace") and not group.text:find("Open board"))
  t.eq("Ctrl-g gi", naive.keymap.hint(switch))
  local nested = app:key_preview(",g").text
  assert(nested:find("界  Open board") and nested:find("Open issues"))
  assert(app:key_preview("g").text:find("Pending requests"))
  assert(app:key_preview("]").text:find("Next turn"))
  t.eq(nil, app:key_preview(" "))
end)

t.it("allows replacing and disabling the key preview", function(app)
  local defaults = require("naive.defaults")
  defaults.setup {
    which_key = function(ctx)
      t.eq(40, ctx.width)
      t.eq(6, ctx.height)
      return { width = 20, height = 3, view = naive.ui.frame {
        title = "Custom", naive.ui.text(ctx.prefix .. ctx.matches[1].keys),
      } }
    end,
  }
  t.eq({ title = "Custom", text = "[i" }, app:key_preview("[", false, 40, 6))
  defaults.setup { which_key = false }
  t.eq(nil, app:key_preview("["))
end)

t.it("groups the nine tab shortcuts in the leader preview", function(app)
  local text = app:key_preview(",", true).text
  assert(text:find("1-9", 1, true) and text:find("Select tab"), text)
  assert(not text:find("Tab 1"), text)
end)
