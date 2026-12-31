local actions = require("naive.defaults.window_actions")
local windows = naive.windows

windows.position = actions.position
function windows.diff_right(base)
  return actions.diff_right(base)
end

return windows
