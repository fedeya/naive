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
  naive.system = function(command, opts, done)
    t.eq("mktemp", command[1])
    t.eq("-d", command[2])
    t.eq("/", opts.cwd)
    done({ code = 0, stdout = command[3]:gsub("XXXXXXXX$", "Abcd1234") .. "\n" })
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
  local rows = app:dialog().rows
  t.eq(1, #rows)
  assert(rows[1]:find("/work/app"))
  app:close()
  run(app, "sessions")
  app:filter("No project")
  assert(table.concat(app:dialog().rows):find("No project"))
end)

t.it("reports scratch creation errors without changing the active session", function(app)
  app:open("/work/app")
  naive.system = function(_, _, done)
    done({ code = 1, stdout = "", stderr = "Permission denied\n" })
  end
  run(app, "scratch")
  t.eq("Cannot create scratch directory · Permission denied", app:notice())
  t.eq("/work/app", app:current().cwd)
end)
