local function map(mode, keys, rhs, opts)
  opts = opts or {}
  if mode == "n" then opts.default = true end
  naive.keymap.set(mode, keys, rhs, opts)
end
local sessions = require("naive.sessions")
local windows = require("naive.defaults.window_actions")
local search = require("naive.search")
local subagents = require("naive.subagents")
local tabs = require("naive.defaults.tab_actions")
local jumplist = require("naive.jumplist")

map("n", "i", naive.panels.insert, { desc = "Edit prompt" })
map("n", "k", function() naive.panels.scroll("up") end, { desc = "Move up" })
map("n", "j", function() naive.panels.scroll("down") end, { desc = "Move down" })
map("n", "<C-u>", function() naive.panels.scroll("half_up") end, { desc = "Scroll up half a page" })
map("n", "<C-d>", function() naive.panels.scroll("half_down") end, { desc = "Scroll down half a page" })
map("n", "<C-b>", function() naive.panels.scroll("page_up") end, { desc = "Scroll up one page" })
map("n", "<C-f>", function() naive.panels.scroll("page_down") end, { desc = "Scroll down one page" })
map("n", "gg", function() naive.panels.scroll("top") end, { desc = "Go to first block" })
map("n", "G", function() naive.panels.scroll("bottom") end, { desc = "Follow output" })
map("n", "za", naive.panels.toggle_fold, { desc = "Toggle fold" })

local function toggle_terminal() naive.terminals.toggle() end
map("n", "<F12>", toggle_terminal, { desc = "Toggle terminal" })
map("i", "<F12>", toggle_terminal, { desc = "Toggle terminal" })
map("t", "<F12>", toggle_terminal, { desc = "Toggle terminal" })
map("t", [[<C-\><C-n>]], naive.panels.normal, { desc = "Normal mode" })

naive.keymap.set({ "n", "x", "o" }, "n", search.next, { desc = "Next match", default = true })
naive.keymap.set({ "n", "x", "o" }, "N", search.previous, { desc = "Previous match", default = true })
naive.keymap.set({ "n", "x", "o" }, "/", search.forward, { desc = "Search document", default = true })
naive.keymap.set({ "n", "x", "o" }, "?", search.backward, { desc = "Search document backward", default = true })

for key, motion in pairs({ j = "row_down", k = "row_up", gj = "down", gk = "up" }) do
  naive.keymap.set({ "n", "x" }, key, naive.motions[motion], { default = true })
end
for key, motion in pairs({ j = "down", k = "up", gj = "row_down", gk = "row_up" }) do
  naive.keymap.set("o", key, naive.motions[motion], { default = true })
end

map("n", ":", naive.commands.open, { desc = "Commands" })
map("n", "<CR>", subagents.enter, { desc = "Open subagent" })
map("n", "<C-c>", naive.sessions.interrupt, { desc = "Interrupt turn" })
map("n", "<C-^>", naive.sessions.alternate, { desc = "Last session" })
map("n", "<C-o>", jumplist.back, { desc = "Older jump" })
map("n", "<C-i>", jumplist.forward, { desc = "Newer jump" })

map("n", "[s", sessions.previous, { desc = "Previous session" })
map("n", "]s", sessions.next, { desc = "Next session" })
map("n", "[p", sessions.previous_project, { desc = "Show the previous project" })
map("n", "]p", sessions.next_project, { desc = "Show the next project" })
map("n", "[t", "<Cmd>prevturn<CR>")
map("n", "]t", "<Cmd>nextturn<CR>")
map("n", "[r", sessions.previous_request, { desc = "Previous pending request" })
map("n", "]r", sessions.next_request, { desc = "Next pending request" })

local function window(keys, action, opts)
  map("n", "<C-w>" .. keys, action, opts)
  map("n", "<prefix>w" .. keys, action, opts)
end

window("s", "<Cmd>split<CR>")
window("t", "<Cmd>splitsh<CR>")
window("e", "<Cmd>splitedit<CR>")
window("v", "<Cmd>vsplit<CR>")
window("c", "<Cmd>close<CR>")
window("z", "<Cmd>zoom<CR>")
window("x", "<Cmd>swap<CR>")
window("r", "<Cmd>resize<CR>")
window("+", "<Cmd>grow<CR>")
window("-", "<Cmd>shrink<CR>")

for key, dir in pairs({ h = "left", j = "down", k = "up", l = "right" }) do
  local focus = function() naive.panels.focus(dir) end
  local desc = "Focus " .. dir
  map("n", "<C-" .. key .. ">", focus, { desc = desc })
  map("i", "<C-" .. key .. ">", focus, { desc = desc })
  window(key, focus, { desc = desc })
  map("t", "<C-" .. key .. ">", function()
    if naive.panels.neighbor(dir) then return focus end
  end, { expr = true })
end

map("n", "H", "<Cmd>tabprev<CR>")
map("n", "L", "<Cmd>tabnext<CR>")
map("n", "g<Tab>", "<Cmd>tablast<CR>")
map("n", "gt", "<Cmd>tabnext<CR>")
map("n", "gT", "<Cmd>tabprev<CR>")
map("n", "gd", "<Cmd>diff<CR>", { desc = "Review local git diff" })
map("n", "gr", "<Cmd>review<CR>", { desc = "Pull request review" })
map("n", "gl", "<Cmd>links<CR>")
naive.keymap.set({ "n", "x" }, "gx", require("naive.links").open_at, { desc = "Open link under cursor", default = true })
map("n", "gu", "<Cmd>parent<CR>", { desc = "Parent conversation" })
map("n", "gs", "<Cmd>settle<CR>")
map("n", "gD", "<Cmd>delete<CR>")
require("naive.defaults.objects")

map("n", "gay", naive.requests.approve, { desc = "Approve request" })
map("n", "gan", naive.requests.decline, { desc = "Decline request" })
map("n", "gas", "<Cmd>subagents<CR>", { desc = "Subagents" })
map("n", "gac", "<Cmd>chat<CR>")
map("n", "gaa", "<Cmd>options<CR>")
map("n", "gag", "<Cmd>agent<CR>")
map("n", "gau", "<Cmd>usage<CR>")
map("n", "gam", "<Cmd>options model<CR>", { desc = "Model" })
map("n", "gar", "<Cmd>options reasoning<CR>", { desc = "Reasoning" })
map("n", "gap", "<Cmd>options permissions<CR>", { desc = "Permissions" })
map("n", "gax", "<Cmd>interrupt<CR>")

map("n", "<prefix>d", "<Cmd>quit<CR>", { desc = "Detach" })
map("n", "<prefix>n", "<Cmd>new<CR>")
map("n", "<prefix>s", "<Cmd>sessions<CR>")
map("n", "<prefix>p", "<Cmd>projects<CR>")
map("n", "<prefix>o", "<Cmd>terminals<CR>")
map("n", "<prefix>r", "<Cmd>requests<CR>")
map("n", "<prefix>e", "<Cmd>edit<CR>")
map("n", "<prefix>t", "<Cmd>shell<CR>")
map("n", "<prefix>D", "<Cmd>delete<CR>")
map("n", "<prefix>x", "<Cmd>interrupt<CR>")
map("n", "<prefix>ac", "<Cmd>chat<CR>")
map("n", "<prefix>as", "<Cmd>subagents<CR>", { desc = "Subagents" })
map("n", "<prefix>ab", "<Cmd>parent<CR>", { desc = "Parent conversation" })
map("n", "<prefix>b", function() naive.g.hide_sidebar = not naive.g.hide_sidebar end, { desc = "Toggle sidebar" })
local root = { scope = "root" }
map("n", "<prefix>B", function() naive.tabs.toggle_bar(root) end, { desc = "Toggle tab bar" })
map("n", "<prefix>c", tabs.new, { desc = "New shell tab" })
map("n", "<prefix>L", function() naive.tabs.last(root) end, { desc = "Last tab" })
for key, direction in pairs({ h = "left", j = "down", k = "up", l = "right" }) do
  map("n", "<prefix>" .. key, function() windows.move_divider(direction) end,
    { desc = "Move divider " .. direction, repeat_ms = 500 })
end
map("n", "<prefix>]", function() naive.tabs.next(root) end, { desc = "Next tab" })
map("n", "<prefix>[", function() naive.tabs.previous(root) end, { desc = "Previous tab" })
map("n", "<prefix>X", function() naive.tabs.close(root) end, { desc = "Close tab" })
map("n", "<prefix>%", tabs.right, { desc = "New shell right" })
map("n", '<prefix>"', tabs.down, { desc = "New shell below" })
map("n", "<prefix>z", "<Cmd>zoom<CR>")
map("n", "<prefix>,", function() tabs.rename(root) end, { desc = "Rename tab" })
for i = 1, 9 do
  map("n", "<prefix>" .. i, function() naive.tabs.select(i, root) end, { desc = "Tab " .. i })
end
map("n", "<prefix><leader>", naive.sessions.alternate, { desc = "Last session" })

local scope = naive.scope("defaults.keymaps", { clear = true })
for _, entry in ipairs({
  { "yi", "Yank" },
  { "g", "Go" },
  { "ga", "Agent" },
  { "<C-w>", "Windows" },
  { "<prefix>w", "Windows" },
  { "<prefix>a", "Agent" },
}) do
  scope:defer(naive.keymap.group(entry[1], entry[2]))
end

local leader_maps = {
  { "<leader><leader>", "<Cmd>smart<CR>" },
  { "<leader>n", "<Cmd>new<CR>" },
  { "<leader>r", "<Cmd>requests<CR>" },
  { "<leader>e", "<Cmd>edit<CR>" },
  { "<leader>t", "<Cmd>shell<CR>" },
}

local M = {}

---@param enabled boolean
function M.set_leader(enabled)
  for _, entry in ipairs(leader_maps) do
    if enabled then
      map("n", entry[1], entry[2], entry[3])
    else
      naive.keymap.del("n", entry[1], { default = true })
    end
  end
end

M.set_leader(true)

return M
