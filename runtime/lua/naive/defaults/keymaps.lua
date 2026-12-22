---@type Naive.Pickers
local pickers = require("naive.pickers")
local commands = require("naive.commands")
local sessions = require("naive.sessions")
local map = naive.keymap.set

---@param id string
---@param keys string
---@param run fun()
---@param name string
local function command(id, keys, run, name)
  map("n", keys, run, { desc = name })
  commands.add(id, run, name)
end

map("n", ":", commands.open, { desc = "Commands" })
command("new", "<leader>n", pickers.new_session, "New session")
command("sessions", "<leader>s", pickers.sessions, "Find session")
command("settle", "<leader>d", sessions.settle, "Settle session")
command("delete", "<leader>D", sessions.delete, "Delete session")
map("n", "[s", sessions.previous, { desc = "Previous session" })
map("n", "]s", sessions.next, { desc = "Next session" })
command("projects", "<leader>p", pickers.projects, "Switch project")
command("open", "<leader>o", pickers.open, "Terminal / nvim")
command("shell", "<leader>t", pickers.shell, "Open shell")
command("edit", "<leader>e", pickers.editor, "Open Neovim")

-- Vim owns plain keys while the prompt has text. These leader keys work there too.
map("n", "<leader>ay", naive.requests.approve, { desc = "Approve request" })
map("n", "<leader>an", naive.requests.decline, { desc = "Decline request" })
-- Hints show the last key of an action.
map("n", "y", naive.requests.approve, { desc = "Approve request" })
map("n", "n", naive.requests.decline, { desc = "Decline request" })
command("requests", "<leader>r", pickers.requests, "Pending requests")

naive.g.which_key_groups = { ["<leader>w"] = "Windows", ["<leader>a"] = "Agent" }

---@type Naive.Windows
local windows = naive.windows
command("options", "<leader>aa", function() pickers.options() end, "All options")
command("agent", "<leader>ag", pickers.agent, "Choose agent")
map("n", "<leader>am", function() pickers.options("model") end, { desc = "Model" })
map("n", "<leader>ar", function() pickers.options("reasoning") end, { desc = "Reasoning" })
map("n", "<leader>ap", function() pickers.options("permissions") end, { desc = "Permissions" })
command("split", "<leader>ws", function() windows.split("down") end, "Split down")
command("splitsh", "<leader>wt", function()
  naive.terminals.open({ split = "down" })
end, "Shell below")
command("splitedit", "<leader>we", function()
  naive.terminals.open({ command = { "nvim", "." }, split = "right" })
end, "Neovim right")
command("vsplit", "<leader>wv", function() windows.split("right") end, "Split right")
command("close", "<leader>wc", windows.close, "Close window")
command("zoom", "<leader>wz", windows.zoom, "Toggle zoom")
command("swap", "<leader>wx", windows.swap, "Swap windows")
command("grow", "<leader>w+", function() windows.resize(10) end, "Grow window")
command("shrink", "<leader>w-", function() windows.resize(-10) end, "Shrink window")
command("prevturn", "[t", windows.previous_turn, "Previous turn")
command("nextturn", "]t", windows.next_turn, "Next turn")
command("selectturn", "v", windows.select_turn, "Select turn")
local side = require("naive.side")
commands.add("side", side.open, "Open side chat")
commands.add("parent", side.parent, "Go to parent session")
commands.add("children", side.children, "Find child session")
commands.add("promote", side.promote, "Make session independent")
commands.add("here", require("naive.checkouts").here, "Work in the project directory")
commands.add("quit", naive.quit, "Quit Naive")
