-- What the workspace does by itself, without anybody looking at it.
require("naive.handoff")
require("naive.idle")
require("naive.moves")
require("naive.opencode_moves")
require("naive.titles")
require("naive.recap")
require("naive.suggestions")

-- Entering a session resumes its schedules in a single process. Nobody enters
-- one in a daemon, so it resumes them once init.lua has registered its actions.
if naive.role == "daemon" then
  naive.defer(1000, function()
    naive.emit("daemon.start", {})
  end, true)
end
