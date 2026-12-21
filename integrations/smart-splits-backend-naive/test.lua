-- Run in a clean, headless Neovim with the smart-splits.nvim checkout as arg[1].
local root = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h")
vim.opt.runtimepath:prepend(assert(arg[1], "Pass the path to smart-splits.nvim"))
vim.opt.runtimepath:prepend(root)
vim.env.NAIVE_SOCKET = nil
local backend = require("smart-splits-backend-naive")
assert(not backend.detect())

---@type string[][]
local calls = {}
local status = 0
---@param argv string[]
vim.system = function(argv)
  calls[#calls + 1] = argv
  return {
    ---@param timeout integer
    wait = function(_, timeout)
      assert(timeout > 0)
      return { code = status }
    end,
  }
end
vim.env.NAIVE_BIN = vim.v.progpath
vim.env.NAIVE_SOCKET = "/unused"
vim.env.NAIVE_TERMINAL_ID = "42"
dofile(root .. "/example.lua")
assert(backend.detect())

---@param keys string
local function press(keys)
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes(keys, true, false, true), "mx", false)
end

vim.cmd("rightbelow vsplit")
assert(vim.fn.winnr() == 2)
press("<C-h>")
assert(vim.fn.winnr() == 1 and #calls == 0)
press("<C-h>")
assert(#calls == 1)
assert(vim.deep_equal(calls[1], { vim.v.progpath, "window", "focus", "left" }))
assert(backend.resize("down", { amount = 5 }))
assert(vim.deep_equal(calls[2], { vim.v.progpath, "window", "resize", "down", "5" }))
status = 1
assert(backend.move("up") == false)
for _, result in ipairs(require("smart-splits.protocol_tests").run(backend)) do
  assert(result.ok == true, vim.inspect(result))
end
print("Naive smart-splits checks passed")
