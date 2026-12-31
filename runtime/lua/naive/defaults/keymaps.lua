local function map(mode, keys, rhs, opts)
  opts = opts or {}
  if mode == "n" then opts.default = true end
  naive.keymap.set(mode, keys, rhs, opts)
end
local pickers = require("naive.pickers")
local sessions = require("naive.sessions")
local windows = require("naive.defaults.window_actions")
local search = require("naive.search")
local subagents = require("naive.subagents")
local tabs = require("naive.defaults.tab_actions")
local jumplist = require("naive.jumplist")

map("n", "i", "<Cmd>prompt.insert<CR>")
map("n", "k", "<Cmd>transcript.up<CR>")
map("n", "j", "<Cmd>transcript.down<CR>")
map("n", "<C-u>", "<Cmd>transcript.scroll_up<CR>")
map("n", "<C-d>", "<Cmd>transcript.scroll_down<CR>")
map("n", "<C-b>", "<Cmd>transcript.page_up<CR>")
map("n", "<C-f>", "<Cmd>transcript.page_down<CR>")
map("n", "gg", "<Cmd>transcript.first<CR>")
map("n", "G", "<Cmd>transcript.follow<CR>")
map("n", "<C-h>", "<Cmd>panels.left<CR>")
map("n", "<C-j>", "<Cmd>panels.down<CR>")
map("n", "<C-k>", "<Cmd>panels.up<CR>")
map("n", "<C-l>", "<Cmd>panels.right<CR>")
map("n", "za", "<Cmd>transcript.toggle_fold<CR>")
map("n", "<F12>", "<Cmd>terminal.toggle<CR>")
map("i", "<F12>", "<Cmd>terminal.toggle<CR>")
map("t", "<F12>", "<Cmd>terminal.toggle<CR>")
map("t", [[<C-\><C-n>]], "<Cmd>normal<CR>")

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
map("n", "<C-^>", "<Cmd>sessions.alternate<CR>", { desc = "Last session" })
map("n", "<C-o>", jumplist.back, { desc = "Older jump" })
map("n", "<C-i>", jumplist.forward, { desc = "Newer jump" })

map("n", "[s", sessions.previous, { desc = "Previous session" })
map("n", "]s", sessions.next, { desc = "Next session" })
map("n", "[p", sessions.previous_project, { desc = "Show the previous project" })
map("n", "]p", sessions.next_project, { desc = "Show the next project" })
map("n", "[t", naive.windows.previous_turn)
map("n", "]t", naive.windows.next_turn)
map("n", "[r", sessions.previous_request, { desc = "Previous pending request" })
map("n", "]r", sessions.next_request, { desc = "Next pending request" })

local function window(keys, action, opts)
  map("n", "<C-w>" .. keys, action, opts)
  map("n", "<prefix>w" .. keys, action, opts)
end

window("s", windows.split_down)
window("t", windows.shell_below)
window("e", windows.editor_right)
window("v", windows.split_right)
window("c", naive.windows.close, { desc = "Close window" })
window("z", naive.windows.zoom)
window("x", naive.windows.swap)
window("r", windows.resize)
window("+", windows.grow)
window("-", windows.shrink)
window("h", "<Cmd>panels.left<CR>", { desc = "Focus left" })
window("j", "<Cmd>panels.down<CR>", { desc = "Focus down" })
window("k", "<Cmd>panels.up<CR>", { desc = "Focus up" })
window("l", "<Cmd>panels.right<CR>", { desc = "Focus right" })

map("n", "H", naive.tabs.previous, { desc = "Previous tab" })
map("n", "L", naive.tabs.next, { desc = "Next tab" })
map("n", "g<Tab>", naive.tabs.last, { desc = "Last tab" })
map("n", "gt", naive.tabs.next, { desc = "Next tab" })
map("n", "gT", naive.tabs.previous, { desc = "Previous tab" })
map("n", "gd", require("naive.diff").open, { desc = "Review local git diff" })
map("n", "gr", require("naive.review").menu, { desc = "Pull request review" })
map("n", "gl", require("naive.links").pick, { desc = "Open agent link" })
naive.keymap.set({ "n", "x" }, "gx", require("naive.links").open_at, { desc = "Open link under cursor", default = true })
map("n", "gu", require("naive.side").parent, { desc = "Parent conversation" })
map("n", "gs", sessions.settle, { desc = "Settle session" })
map("n", "gD", sessions.delete, { desc = "Delete session" })
require("naive.defaults.objects")

map("n", "gay", naive.requests.approve, { desc = "Approve request" })
map("n", "gan", naive.requests.decline, { desc = "Decline request" })
map("n", "gas", subagents.pick, { desc = "Subagents" })
map("n", "gac", naive.tabs.agent, { desc = "Open agent tab" })
map("n", "gaa", pickers.options)
map("n", "gag", pickers.agent)
map("n", "gau", require("naive.usage"))
map("n", "gam", function() pickers.options("model") end, { desc = "Model" })
map("n", "gar", function() pickers.options("reasoning") end, { desc = "Reasoning" })
map("n", "gap", function() pickers.options("permissions") end, { desc = "Permissions" })
map("n", "gax", sessions.interrupt)

map("n", "<prefix>d", naive.quit, { desc = "Detach" })
map("n", "<prefix>n", pickers.new_session)
map("n", "<prefix>s", pickers.sessions)
map("n", "<prefix>p", pickers.projects)
map("n", "<prefix>o", pickers.terminals)
map("n", "<prefix>r", pickers.requests)
map("n", "<prefix>e", pickers.editor)
map("n", "<prefix>t", pickers.shell)
map("n", "<prefix>D", sessions.delete)
map("n", "<prefix>x", sessions.interrupt)
map("n", "<prefix>ac", naive.tabs.agent, { desc = "Open agent tab" })
map("n", "<prefix>as", subagents.pick, { desc = "Subagents" })
map("n", "<prefix>ab", require("naive.side").parent, { desc = "Parent conversation" })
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
map("n", "<prefix>z", naive.windows.zoom, { desc = "Toggle zoom" })
map("n", "<prefix>,", function() tabs.rename(root) end, { desc = "Rename tab" })
for i = 1, 9 do
  map("n", "<prefix>" .. i, function() naive.tabs.select(i, root) end, { desc = "Tab " .. i })
end
map("n", "<prefix><leader>", "<Cmd>sessions.alternate<CR>", { desc = "Last session" })

map("t", "<C-h>", "<Cmd>panels.left<CR>")
map("t", "<C-j>", "<Cmd>panels.down<CR>")
map("t", "<C-k>", "<Cmd>panels.up<CR>")
map("t", "<C-l>", "<Cmd>panels.right<CR>")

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
  { "<leader><leader>", pickers.smart, { desc = "Switch session or project" } },
  { "<leader>n", pickers.new_session },
  { "<leader>r", pickers.requests },
  { "<leader>e", pickers.editor },
  { "<leader>t", pickers.shell },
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
