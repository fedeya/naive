local t = require("test")
local map, del, hint = naive.keymap.set, naive.keymap.del, naive.keymap.hint
naive.g.mapleader = ","

local function run_once()
  del("n", "<leader>y")
  naive.notify("Ran once")
end

local function install()
  map("n", "<leader>y", run_once)
  naive.commands.add("once", run_once, { desc = "Run once" })
  t.eq(",y", hint(install))
  t.eq(nil, hint(run_once))
end
map("n", "<leader>y", install)

t.it("replaces a running mapping and updates hints and previews after each action", function(app)
  app:feed(",y")
  t.eq(nil, hint(install))
  t.eq(",y", hint(run_once))
  assert(app:key_preview(",").text:find("Run once"))
  app:feed(",y")
  t.eq("Ran once", app:notice())
  t.eq(nil, hint(run_once))
  assert(not app:key_preview(",").text:find("Run once"))
end)

map("n", "Y", function()
  map("n", "<leader>yx", "<Cmd>transcript.follow<CR>")
  del("n", "G")
  del("n", "<leader>y")
end)

t.it("applies prefix deletion and built-in remaps to the live map", function(app)
  app:feed("Y")
  t.eq(nil, hint(install))
  t.eq(",yx", hint("transcript.follow"))
end)

local weak = setmetatable({}, { __mode = "v" })
map("n", "U", function()
  local function temporary() del("n", "V") end
  weak[1] = temporary
  map("n", "V", temporary)
end)

t.it("releases a callback when its last binding is deleted", function(app)
  app:feed("U")
  collectgarbage("collect")
  assert(weak[1])
  app:feed("V")
  collectgarbage("collect")
  t.eq(nil, weak[1])
end)

map("n", "T", function()
  local ok = naive.try_action(function()
    del("n", "<leader>y")
    error("cancel")
  end)
  t.eq(false, ok)
end)
map("n", "R", function()
  assert(naive.try_action(function() del("n", "<leader>y") end))
end)

t.it("keeps only changes from successful nested actions", function(app)
  app:feed("T")
  t.eq(",y", hint(install))
  app:feed("R")
  t.eq(nil, hint(install))
end)

local function refuses(message, ...)
  local ok, err = pcall(map, ...)
  assert(not ok and tostring(err):find(message, 1, true), tostring(err))
end
refuses("<Cmd>", "n", "X", "transcript.follow")
refuses("<Cmd>", "n", "X", "quit")
refuses("<Cmd>", "t", "<C-h>", "panels.left")
refuses("<Cmd>", "t", "<C-h>", "normal")
refuses("<Cmd>command<CR>", "t", "<C-h>", "dw")
refuses("require a function", "t", "<C-h>", "<Cmd>panels.left<CR>", { expr = true })
for _, key in ipairs { "<C-g>", "<CR>", "<Tab>", "<prefix>g" } do
  refuses("printable", "n", key, "dw")
  refuses("printable", "n", key, function() return "dw" end, { expr = true })
  refuses("printable", "n", key, naive.motions.down)
end
map("n", "W", "w.e")
refuses("printable", "x", "<C-g>", function() end)
refuses("printable", "o", "<Tab>", function() end)
