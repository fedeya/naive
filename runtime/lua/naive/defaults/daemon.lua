require("naive.backfill")
require("naive.handoff")
require("naive.idle")
require("naive.lineage")
require("naive.moves")
require("naive.claude_moves")
require("naive.opencode_moves")
require("naive.titles")
require("naive.recap")
require("naive.suggestions")

if naive.role == "daemon" then
  naive.defer(1000, function()
    naive.workspace.daemon_ready:set(true)
  end, true)
end
