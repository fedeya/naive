---@type Naive.Pickers
local pickers = require("naive.pickers")
naive.keymap.set("n", "<leader>p", pickers.projects, { desc = "Switch project" })
naive.keymap.set("n", "<leader>n", pickers.new_session, { desc = "New session" })
naive.keymap.set("n", "<leader>o", pickers.open, { desc = "Terminal / nvim" })
naive.keymap.set("n", "<leader>t", pickers.shell, { desc = "Open shell" })
naive.keymap.set("n", "<leader>e", pickers.editor, { desc = "Open Neovim" })

naive.keymap.set("n", "n", naive.requests.decline, { desc = "Decline request" })
naive.keymap.set("n", "<leader>r", pickers.requests, { desc = "Pending requests" })

naive.g.which_key_groups = { ["<leader>w"] = "Windows" }

---@type Naive.Windows
local windows = naive.windows
local map = naive.keymap.set
map("n", "<leader>wt", function()
  naive.terminals.open({ split = "down" })
end, { desc = "Shell below" })
map("n", "<leader>we", function()
  naive.terminals.open({ command = { "nvim", "." }, split = "right" })
end, { desc = "Neovim right" })
map("n", "<leader>wv", function() windows.split("right") end, { desc = "Split right" })
map("n", "<leader>ws", function() windows.split("down") end, { desc = "Split down" })
map("n", "<leader>wc", windows.close, { desc = "Close window" })
map("n", "<leader>wz", windows.zoom, { desc = "Toggle zoom" })
map("n", "<leader>wx", windows.swap, { desc = "Swap windows" })
map("n", "<leader>w+", function() windows.resize(10) end, { desc = "Grow window" })
map("n", "<leader>w-", function() windows.resize(-10) end, { desc = "Shrink window" })
map("n", "[t", windows.previous_turn, { desc = "Previous turn" })
map("n", "]t", windows.next_turn, { desc = "Next turn" })
map("n", "v", windows.select_turn, { desc = "Select turn" })
