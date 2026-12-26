-- Recreate the linked panel from a private copy, so even commands which
-- edit notes cannot write through to the original epic.
local M = {}
function M.restore(arg)
  local paths = assert(naive.json.decode(arg))
  local epic = require("naive.epic")
  local sessions = naive.sessions.list()
  local _, id = epic.find(sessions, naive.windows.session())
  if not id or not id:match("^[%w-]+$") then return "" end
  local notes = naive.fs.read(paths.source .. "/epics/" .. id .. ".md")
  if not notes then return "" end
  epic.setup({ directory = paths.scratch })
  assert(naive.fs.write(epic.path(id), notes, { mode = "600" }))
  local win = naive.windows.current()
  naive.windows.open(naive.resources.get_or_create { uri = "epic://" .. id },
    { split = "right", collapse_below = 100 })
  if win then naive.defer(0, function() naive.windows.focus(win.id) end) end
  return ""
end
return M
