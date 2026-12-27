local function map(mode, keys, rhs, opts)
  opts = opts or {}
  if mode == "n" then opts.default = true end
  naive.keymap.set(mode, keys, rhs, opts)
end
local pickers = require("naive.pickers")
local sessions = require("naive.sessions")
local windows = require("naive.windows")
local search = require("naive.search")

naive.keymap.set({ "x", "o" }, "n", search.next, { desc = "Next match", default = true })
naive.keymap.set({ "n", "x", "o" }, "N", search.previous, { desc = "Previous match", default = true })
naive.keymap.set({ "n", "x", "o" }, "/", search.forward, { desc = "Search document", default = true })
naive.keymap.set({ "n", "x", "o" }, "?", search.backward, { desc = "Search document backward", default = true })

for key, motion in pairs({ j = "row_down", k = "row_up", gj = "down", gk = "up" }) do
  naive.keymap.set({"n", "x"}, key, naive.motions[motion], {default = true})
end
for key, motion in pairs({ j = "down", k = "up", gj = "row_down", gk = "row_up" }) do
  naive.keymap.set("o", key, naive.motions[motion], {default = true})
end

local function shared(keys, action, opts)
  map("n", "<prefix>" .. keys, action, opts)
  map("n", "<leader>" .. keys, action, opts)
end

map("n", ":", naive.commands.open, { desc = "Commands" })
shared("n", pickers.new_session)
shared("s", pickers.sessions)
map("n", "<leader>d", sessions.settle)
map("n", "<prefix>d", naive.quit, { desc = "Detach" })
shared("D", sessions.delete)
map("n", "[s", sessions.previous, { desc = "Previous session" })
map("n", "]s", sessions.next, { desc = "Next session" })
map("n", "[p", sessions.previous_project, { desc = "Show the previous project" })
map("n", "]p", sessions.next_project, { desc = "Show the next project" })
shared("p", pickers.projects)
shared("o", pickers.open)
shared("t", pickers.shell)
shared("e", pickers.editor)
shared("gd", windows.diff_right)

shared("ay", naive.requests.approve, { desc = "Approve request" })
shared("an", naive.requests.decline, { desc = "Decline request" })
map("n", "n", function(ctx)
  if ctx and ctx.document then return search.next(ctx) end
  naive.requests.decline()
end, { desc = "Next match or decline request" })
map("n", "<C-c>", naive.sessions.interrupt, { desc = "Interrupt turn" })
map("n", "<leader>x", sessions.interrupt)
map("n", "<prefix>x", sessions.interrupt)
shared("r", pickers.requests)
shared("u", require("naive.links").pick)

naive.g.which_key_groups = {
  ["<leader>y"] = "Registers", ["yi"] = "Yank",
  ["<leader>w"] = "Windows", ["<leader>a"] = "Agent",
  ["<leader>g"] = "Git", ["<prefix>g"] = "Git",
  ["<prefix>w"] = "Windows", ["<prefix>a"] = "Agent",
}

local subagents = require("naive.subagents")
shared("as", subagents.pick, { desc = "Subagents" })
shared("ab", require("naive.side").parent, { desc = "Parent conversation" })
map("n", "<CR>", subagents.enter, { desc = "Open subagent" })
shared("ac", naive.tabs.agent, { desc = "Open agent tab" })
shared("aa", pickers.options)
shared("ag", pickers.agent)
shared("au", require("naive.usage"))
shared("am", function() pickers.options("model") end, { desc = "Model" })
shared("ar", function() pickers.options("reasoning") end, { desc = "Reasoning" })
shared("ap", function() pickers.options("permissions") end, { desc = "Permissions" })

shared("ws", windows.split_down)
shared("wt", windows.shell_below)
shared("we", windows.editor_right)
shared("wv", windows.split_right)
shared("wc", naive.windows.close, { desc = "Close window" })
shared("wz", naive.windows.zoom)
shared("wx", naive.windows.swap)
shared("wr", windows.resize)
shared("w+", windows.grow)
shared("w-", windows.shrink)
map("n", "[t", naive.windows.previous_turn)
map("n", "]t", naive.windows.next_turn)
require("naive.defaults.objects")
require("naive.defaults.lists")

local tabs = require("naive.tabs")
shared("b", function() naive.g.hide_sidebar = not naive.g.hide_sidebar end, { desc = "Toggle sidebar" })
shared("B", naive.tabs.toggle_bar, { desc = "Toggle tab bar" })
shared("c", tabs.new, { desc = "New shell tab" })
map("n", "<prefix>L", naive.tabs.last, { desc = "Last tab" })
map("n", "<leader>l", naive.tabs.last, { desc = "Last tab" })
for key, direction in pairs({ h = "left", j = "down", k = "up", l = "right" }) do
  map("n", "<prefix>" .. key, function() windows.move_divider(direction) end,
    { desc = "Move divider " .. direction, repeat_ms = 500 })
end
shared("]", naive.tabs.next, { desc = "Next tab" })
shared("[", naive.tabs.previous, { desc = "Previous tab" })
shared("X", naive.tabs.close, { desc = "Close tab" })
shared("%", tabs.right, { desc = "New shell right" })
shared('"', tabs.down, { desc = "New shell below" })
shared("z", naive.windows.zoom, { desc = "Toggle zoom" })
shared(",", tabs.rename, { desc = "Rename tab" })
for i = 1, 9 do
  shared(tostring(i), function() naive.tabs.select(i) end, { desc = "Tab " .. i })
end
shared("<leader>", "<Cmd>sessions.alternate<CR>", { desc = "Last session" })
map("t", "<C-h>", "panels.left")
map("t", "<C-j>", "panels.down")
map("t", "<C-k>", "panels.up")
map("t", "<C-l>", "panels.right")

shared("wh", "<Cmd>panels.left<CR>", { desc = "Focus left" })
shared("wj", "<Cmd>panels.down<CR>", { desc = "Focus down" })
shared("wk", "<Cmd>panels.up<CR>", { desc = "Focus up" })
shared("wl", "<Cmd>panels.right<CR>", { desc = "Focus right" })
