local pickers = require("naive.pickers")
naive.keymap.set("n", "<leader>p", pickers.projects)
naive.keymap.set("n", "<leader>n", pickers.new_session)
naive.keymap.set("n", "<leader>o", pickers.open, { desc = "open" })
naive.keymap.set("n", "<leader>t", pickers.shell, { desc = "shell" })
naive.keymap.set("n", "<leader>e", pickers.editor, { desc = "nvim" })

local windows = naive.windows
local map = naive.keymap.set
map("n", "<leader>wv", function() windows.split("right") end, { desc = "split right" })
map("n", "<leader>ws", function() windows.split("down") end, { desc = "split down" })
map("n", "<leader>wc", windows.close)
map("n", "<leader>wz", windows.zoom)
map("n", "<leader>wx", windows.swap)
map("n", "<leader>w+", function() windows.resize(10) end)
map("n", "<leader>w-", function() windows.resize(-10) end)
map("n", "[t", windows.previous_turn)
map("n", "]t", windows.next_turn)
map("n", "v", windows.select_turn)
