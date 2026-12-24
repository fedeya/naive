local t = require("test")

t.it("opens the Git diff to the right of the conversation", function(app)
  local opts
  naive.terminals.open = function(args) opts = args end
  app:open("/work/project")
  app:feed(" gd")
  t.eq("right", opts.split)
  assert(table.concat(opts.command, " "):find("git --no-pager diff", 1, true))
end)

t.it("lists the diff shortcut in the command picker", function(app)
  app:feed(":")
  app:filter("diff")
  assert(app:dialog().rows[1]:find("Git diff on the right"))
  assert(app:dialog().rows[1]:find("gd"))
end)
