-- Source from Neovim after smart-splits.nvim v3 is available.
if not vim.env.NAIVE_SOCKET then return end

local root = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h")
vim.opt.runtimepath:prepend(root)
local splits = require("smart-splits")
splits.setup({
  mux = { backend = "smart-splits-backend-naive" },
  move = { at_edge = "stop" },
})

---@type table<string, Naive.SplitDirection>
local directions = { h = "left", j = "down", k = "up", l = "right" }
for key, direction in pairs(directions) do
  vim.keymap.set("n", "<C-" .. key .. ">", splits["move_cursor_" .. direction], {
    desc = "Focus window " .. direction,
  })
end
