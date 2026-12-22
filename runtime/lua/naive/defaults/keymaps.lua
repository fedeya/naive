local map = naive.keymap.set
local pickers = require("naive.pickers")
local sessions = require("naive.sessions")
local windows = require("naive.windows")

map("n", ":", naive.commands.open, { desc = "Commands" })
map("n", "<leader>n", pickers.new_session)
map("n", "<leader>s", pickers.sessions)
map("n", "<leader>d", sessions.settle)
map("n", "<leader>D", sessions.delete)
map("n", "[s", sessions.previous, { desc = "Previous session" })
map("n", "]s", sessions.next, { desc = "Next session" })
map("n", "<leader>p", pickers.projects)
map("n", "<leader>o", pickers.open)
map("n", "<leader>t", pickers.shell)
map("n", "<leader>e", pickers.editor)

-- Vim owns plain keys while the prompt has text. These leader keys work there too.
map("n", "<leader>ay", naive.requests.approve, { desc = "Approve request" })
map("n", "<leader>an", naive.requests.decline, { desc = "Decline request" })
-- Hints show the last key of an action.
map("n", "y", naive.requests.approve)
map("n", "n", naive.requests.decline)
map("n", "<leader>r", pickers.requests)

naive.g.which_key_groups = { ["<leader>w"] = "Windows", ["<leader>a"] = "Agent" }

map("n", "<leader>aa", pickers.options)
map("n", "<leader>ag", pickers.agent)
map("n", "<leader>am", function() pickers.options("model") end, { desc = "Model" })
map("n", "<leader>ar", function() pickers.options("reasoning") end, { desc = "Reasoning" })
map("n", "<leader>ap", function() pickers.options("permissions") end, { desc = "Permissions" })

map("n", "<leader>ws", windows.split_down)
map("n", "<leader>wt", windows.shell_below)
map("n", "<leader>we", windows.editor_right)
map("n", "<leader>wv", windows.split_right)
map("n", "<leader>wc", naive.windows.close)
map("n", "<leader>wz", naive.windows.zoom)
map("n", "<leader>wx", naive.windows.swap)
map("n", "<leader>w+", windows.grow)
map("n", "<leader>w-", windows.shrink)
map("n", "[t", naive.windows.previous_turn)
map("n", "]t", naive.windows.next_turn)
map("n", "v", naive.windows.select_turn)
