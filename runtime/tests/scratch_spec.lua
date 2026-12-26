local t = require("test")
local projects = require("naive.projects")
projects.sources = {}
require("naive.checkouts").create = function() error("unexpected checkout") end

local function run(app, command)
  app:feed(":")
  app:filter(command)
  app:feed("<CR>")
end

t.it("offers a standalone session even with no projects", function(app)
  local created
  naive.fs.tempdir = function(parent, prefix)
    t.eq(naive.paths.data(), parent)
    return parent .. "/" .. prefix .. "Abcd1234"
  end
  naive.sessions.create = function(opts) created = opts end
  run(app, "new")
  assert(app:dialog().rows[1]:find("No project"))
  app:feed("<CR>")
  t.eq(nil, app:dialog())
  t.eq({ cwd = require("naive.paths").data() .. "/.naive-scratch-Abcd1234" }, created)
end)

t.it("keeps a saved scratch session out of project sources and visible in sessions", function(app)
  local path = "/data/.naive-scratch-Abcd1234"
  projects.sources = { function(done) done({ path, "/work/app" }) end }
  app:open(path)
  run(app, "projects")
  t.eq(nil, app:dialog())
  t.eq("No open projects · use :new", app:notice())
  run(app, "new")
  local rows = app:dialog().rows
  t.eq(2, #rows)
  assert(rows[1]:find("/work/app"))
  app:close()
  run(app, "sessions")
  app:filter("No project")
  assert(table.concat(app:dialog().rows):find("No project"))
end)

t.it("reports scratch creation errors without changing the active session", function(app)
  app:open("/work/app")
  naive.fs.tempdir = function() return nil, "Permission denied", "denied" end
  run(app, "scratch")
  t.eq("Cannot create scratch directory · Permission denied", app:notice())
  t.eq("/work/app", app:current().cwd)
end)
