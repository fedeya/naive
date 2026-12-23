-- Named actions let shortcuts and commands share the same function.
local M = {}

---@param direction Naive.Split
local function split(direction)
  if not naive.tabs.is_terminal() then return naive.windows.split(direction) end
  naive.terminals.open({ split = direction, fresh = true })
end

function M.split_down() split("down") end
function M.split_right() split("right") end
function M.grow() naive.windows.resize(10) end
function M.shrink() naive.windows.resize(-10) end

function M.shell_below()
  naive.terminals.open({ split = "down" })
end

function M.editor_right()
  naive.terminals.open({ command = { "nvim", "." }, split = "right" })
end

return M
