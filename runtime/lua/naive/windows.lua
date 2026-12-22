-- Named actions let shortcuts and commands share the same function.
local M = {}

function M.split_down() naive.windows.split("down") end
function M.split_right() naive.windows.split("right") end
function M.grow() naive.windows.resize(10) end
function M.shrink() naive.windows.resize(-10) end

function M.shell_below()
  naive.terminals.open({ split = "down" })
end

function M.editor_right()
  naive.terminals.open({ command = { "nvim", "." }, split = "right" })
end

return M
