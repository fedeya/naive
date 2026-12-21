-- smart-splits handles Neovim's own windows before asking the host to move.
---@alias Naive.SplitDirection "left"|"right"|"up"|"down"
---@class Naive.SmartSplitsBackend
---@field name string
---@field protocol_version string
local M = { name = "naive", protocol_version = "3.0.0" }

---@return boolean
function M.detect()
  return vim.env.NAIVE_SOCKET ~= nil
    and vim.env.NAIVE_TERMINAL_ID ~= nil
    and vim.env.NAIVE_BIN ~= nil
    and vim.fn.executable(vim.env.NAIVE_BIN) == 1
end

---@param action "focus"|"resize"
---@param direction Naive.SplitDirection
---@param cells? number
---@return boolean
local function window(action, direction, cells)
  if not M.detect() then return false end
  local argv = { vim.env.NAIVE_BIN, "window", action, direction }
  if cells then argv[#argv + 1] = tostring(cells) end
  -- The protocol needs the actual result so it can apply move.at_edge.
  local ok, result = pcall(function()
    return vim.system(argv):wait(650)
  end)
  return ok and result.code == 0
end

---@param direction Naive.SplitDirection
---@return boolean
function M.move(direction)
  return window("focus", direction)
end

---@param direction Naive.SplitDirection
---@param opts? {amount?: number}
---@return boolean
function M.resize(direction, opts)
  return window("resize", direction, opts and opts.amount)
end

return M
