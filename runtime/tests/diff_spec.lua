local t = require("test")

t.it("opens the diff on the right with Git's configured pager", function(app)
  local opts
  naive.terminals.open = function(args) opts = args end
  app:open("/work/project")
  app:feed(" gd")
  t.eq("right", opts.split)
  local script = opts.command[3]
  assert(script:find('exec git diff "$@"', 1, true))
  assert(not script:find("--no-pager", 1, true))
  assert(not script:find("--exit-code", 1, true))
end)

t.it("lists the diff shortcut in the command picker", function(app)
  app:feed(":")
  app:filter("diff")
  assert(app:dialog().rows[1]:find("Git diff on the right"))
  assert(app:dialog().rows[1]:find("gd"))
end)

t.it("opens the unstaged diff without a base", function(app)
  local command
  naive.terminals.open = function(opts) command = opts.command end
  app:open("/work/project")
  app:feed(":")
  app:filter("diff")
  app:feed("<CR>")
  t.eq(4, #command)
  assert(command[3]:find("No unstaged changes.", 1, true))
end)

t.it("passes the diff base as a single shell argument", function(app)
  local opts
  naive.terminals.open = function(args) opts = args end
  app:open("/work/project")
  for _, base in ipairs({ "main", "origin/main", "topic/$(id)" }) do
    app:feed(":")
    app:filter("diff " .. base)
    app:feed("<CR>")
    t.eq("right", opts.split)
    t.eq(base, opts.command[5])
    assert(opts.command[3]:find('--merge-base --end-of-options "$1" --', 1, true))
    assert(not opts.command[3]:find(base, 1, true))
  end
end)
