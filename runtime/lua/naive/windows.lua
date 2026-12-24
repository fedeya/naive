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

function M.diff_right()
  -- Keep short diffs and Git errors visible until the reader presses q.
  local diff = [[
    {
      git rev-parse --show-toplevel >/dev/null &&
      git --no-pager diff --color=always --exit-code &&
      echo "No unstaged changes."
    } 2>&1 | less -R -+F
  ]]
  naive.terminals.open({ command = { "sh", "-c", diff }, split = "right" })
end

return M
