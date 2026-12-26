local t = require("test")

local function progress()
  local ctx = { width = 100, height = 24, elapsed_ms = 0 }
  local render = require("naive.notifications").render
  local view, delay = render(ctx, 1)
  local count = 1
  while render(ctx, count + 1) do count = count + 1 end
  return view.view[2].text, delay, count
end

local function update(app, command)
  app:feed(":")
  app:filter(command or "update")
  app:feed("<CR>")
end

t.it("updates the executable checkout once and restarts only after building", function(app)
  app:open("/work/other")
  naive.executable = "/work/naive app/target/release/naive"
  -- The test finishes each command itself, outside any callback.
  naive.sessions.list = function() return {} end
  local calls, finish, restarted = {}, nil, false
  naive.restart = function(opts) t.eq(false, opts.force) restarted = true end
  naive.system = function(argv, opts)
    t.eq("/work/naive app", opts.cwd)
    calls[#calls + 1] = argv
    return naive.task.wait(function(done) finish = done end)
  end
  update(app)
  t.eq({ "Checking Naive", 90, 1 }, { progress() })
  update(app)
  t.eq(1, #calls)
  t.eq({ "Update already in progress", nil, 2 }, { progress() })
  finish({ code = 0, stdout = "## main...origin/main [behind 1]\n" })
  t.eq({ "Updating Naive", 90, 2 }, { progress() })
  t.eq({ "git", "pull", "--ff-only", "--no-rebase", "--no-autostash", "origin", "main" }, calls[2])
  finish({ code = 0, stdout = "" })
  t.eq({ "Building Naive", 90, 2 }, { progress() })
  t.eq({ "cargo", "build", "--locked", "--bin", "naive", "--target-dir", "target", "--release" }, calls[3])
  update(app, "update!")
  t.eq(3, #calls)
  t.eq(false, restarted)
  finish({ code = 0 })
  t.eq(true, restarted)
  t.eq({ "Restarting Naive", nil, 3 }, { progress() })
end)

t.it("leaves other branches and local changes alone", function(app)
  naive.executable = "/src/target/debug/naive"
  local status
  naive.system = function(argv)
    t.eq("status", argv[2])
    return { code = 0, stdout = status }
  end
  status = "## feature...origin/feature\n"
  update(app)
  assert(progress():find("main branch"))
  status = "## main\n M Cargo.lock\n"
  update(app)
  assert(progress():find("clean"))
end)

t.it("keeps the workspace open on Git and Cargo failures and permits retry", function(app)
  naive.executable = "/src/target/debug/naive"
  local fail
  naive.restart = function() error("unexpected restart") end
  naive.system = function(argv)
    if argv[2] == fail then return { code = 1, stderr = "error: " .. fail } end
    return { code = 0, stdout = "## main\n" }
  end
  for _, step in ipairs({ "pull", "build" }) do
    fail = step
    update(app)
    local notice, delay = progress()
    t.eq(nil, delay)
    assert(notice:find("error: " .. step), notice)
  end
end)

t.it("refuses a normal update before touching Git if terminals are open", function(app)
  app:terminal_tab()
  naive.system = function() error("unexpected Git operation") end
  update(app)
  t.eq("Open terminals · use :update! to force", app:notice())
end)

t.it("forces only after a successful build and carries only running threads", function(app)
  naive.executable = "/src/target/debug/naive"
  local restart, notice, fail
  naive.sessions.list = function()
    return {
      { busy = true, uuid = "running", saved = true, status = "working" },
      { busy = true, uuid = "approval", saved = true, status = "needs_input" },
      { busy = true, uuid = "sending", saved = true, status = "sending" },
      { uuid = "finished", saved = true, status = "done" },
    }
  end
  naive.restart = function(opts) restart = opts end
  naive.notify = function(text) notice = text end
  naive.system = function(argv)
    if fail and argv[1] == "cargo" then return { code = 1, stderr = "error: build" } end
    return { code = 0, stdout = "## main\n" }
  end
  update(app)
  t.eq("Active sessions · use :update! to force", notice)
  t.eq(nil, restart)
  fail = true
  update(app, "update!")
  t.eq(nil, restart)
  fail = false
  update(app, "update!")
  t.eq({ force = true, data = "update:running" }, restart)
end)

t.it("updates around working agents when they survive a restart", function(app)
  naive.executable = "/src/target/debug/naive"
  naive.keeps_agents = true
  local restart, notice
  local sessions = {
    { busy = true, uuid = "running", saved = true, status = "working" },
    { busy = true, uuid = "approval", saved = true, status = "needs_input" },
  }
  naive.sessions.list = function() return sessions end
  naive.restart = function(opts) restart = opts end
  naive.notify = function(text) notice = text end
  naive.system = function() return { code = 0, stdout = "## main\n" } end
  update(app)
  -- The IDs only matter if the new version cannot continue a turn.
  t.eq({ force = false, data = "update:running" }, restart)

  restart = nil
  sessions[3] = { busy = true, uuid = "new", status = "preparing" }
  update(app)
  t.eq("Active sessions · use :update! to force", notice)
  t.eq(nil, restart)
end)

t.it("sends progress and failures to a provider without handles", function(app)
  naive.executable = "/src/target/debug/naive"
  local messages = {}
  naive.notify = function(content, opts)
    messages[#messages + 1] = { content, opts.kind }
  end
  naive.system = function(argv)
    if argv[1] == "cargo" then return { code = 1, stderr = "error: missing dependency" } end
    return { code = 0, stdout = "## main\n" }
  end
  update(app, "update!")
  t.eq({
    { "Checking Naive", "loading" },
    { "Updating Naive", "loading" },
    { "Building Naive", "loading" },
    { "Building Naive failed · error: missing dependency", "error" },
  }, messages)
end)
