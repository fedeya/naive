local t = require("test")
local module = "naive.worktrees"
local function run(text)
  local item = assert(naive.commands.complete(text or "worktrees")[1])
  item.run()
end
local day = 86400
local root, path = "/project", "/trees/old branch"
local function tree(dir, branch, extra)
  return "worktree " .. dir .. "\0HEAD abc\0branch refs/heads/" .. branch .. (extra or "") .. "\0\0"
end

local function fixture()
  local data = {
    sessions = {},
    terminals = {},
    calls = {},
    timers = {},
    notices = {},
    git = tree(root, "main") .. tree(path, "old"),
  }
  local by_uuid = {}
  function data.add(cwd, days)
    local session = {
      id = #data.sessions + 1,
      uuid = "session-" .. (#data.sessions + 1),
      cwd = cwd,
      root = root,
      status = "done",
      ready = true,
      background = 0,
      updated_at = (os.time() - day * days) * 1000000,
    }
    table.insert(data.sessions, session)
    by_uuid[session.uuid] = session
    return session
  end
  data.add(root, 12).active = true
  data.old = data.add(path, 8)
  naive.sessions.list = function(opts)
    if opts and opts.uuid then
      return { by_uuid[opts.uuid] }
    end
    if opts and opts.writable and data.owned_elsewhere then
      return {}
    end
    return data.sessions
  end
  naive.terminals.list = function()
    return data.terminals
  end
  naive.notify = function(message)
    table.insert(data.notices, message)
  end
  naive.defer = function(ms, fn)
    data.timers[ms] = fn
  end
  naive.system = function(argv, opts)
    local out = ""
    if argv[1] == "git" and argv[2] == "worktree" then
      t.eq(root, opts.cwd)
      assert(opts.binary)
      if data.git_error then
        return { error = "No Git" }
      end
      out = data.git
    elseif argv[1] == "git" and argv[2] == "rev-parse" then
      if data.before_check then
        data.before_check()
      end
      out = (data.resolved or opts.cwd) .. "\n" .. root .. "/.git\n"
    elseif argv[1] == "du" then
      t.eq({ "du", "-sk", path }, argv)
      out = "1572864\t" .. path .. "\n"
    else
      t.eq({ "/tools/clean", "--cache" }, argv)
      table.insert(data.calls, opts.cwd)
      if data.fail then
        return { code = 1, stderr = "Failed" }
      end
    end
    return { code = 0, stdout = out }
  end
  function data.enable(days)
    naive.pack.add(module, { cleanup = { [root] = { command = { "/tools/clean", "--cache" }, after_days = days } } })
  end
  return data
end

t.it("inspects disk use without a policy and ignores missing worktrees", function()
  local d = fixture()
  d.git = d.git .. tree("/gone", "gone", "\0prunable missing")
  local dialogs = 0
  naive.ui.select = function(items, opts)
    dialogs = dialogs + 1
    if dialogs == 1 then
      t.eq(1, #items)
      local label, detail = opts.format_item(items[1])
      t.eq("old", label)
      t.eq("1.5 GiB · Idle 8d", detail)
      return items[1]
    end
    t.eq({ "Close" }, items)
  end
  naive.pack.add(module)
  run("worktrees size")
  t.eq(2, dialogs)
  t.eq({}, d.calls)
end)

t.it("manual cleanup requires an explicit choice and checks activity again", function()
  local d = fixture()
  d.enable()
  t.eq(nil, d.timers[60000])
  local choice = "Close"
  naive.ui.select = function(items)
    if items[1] == "Close" then
      t.eq("Run cleanup", items[2])
      return choice
    end
    return items[1]
  end
  run()
  t.eq({}, d.calls)
  choice = "Run cleanup"
  d.before_check = function()
    d.old.busy = true
  end
  run()
  t.eq({}, d.calls)
  d.before_check, d.old.busy = nil, false
  run()
  t.eq({ path }, d.calls)
end)

t.it("cleans once per idle period and uses the newest session in a worktree", function()
  local d = fixture()
  d.enable(7)
  local other = d.add(path .. "/src", 1)
  d.add(path .. "-other", 1).busy = true
  d.git = d.git .. tree("/unowned", "unowned") .. tree("/locked", "locked", "\0locked keep")
  d.add("/locked", 20)
  d.timers[60000]()
  t.eq({}, d.calls)
  other.updated_at = other.updated_at - 6 * day * 1000000
  d.timers[day * 1000]()
  d.timers[day * 1000]()
  t.eq({ path }, d.calls)
end)

t.it("protects sessions, terminals, replacement directories and changed registrations", function()
  local d = fixture()
  d.enable(7)
  local sweep = d.timers[60000]
  for _, key in ipairs { "busy", "queued", "active", "has_draft", "send_failed", "background" } do
    local old = d.old[key]
    d.old[key] = key == "background" and 1 or true
    sweep()
    d.old[key] = old
  end
  d.terminals = { { cwd = path .. "/src" } }
  sweep()
  d.terminals = {}
  d.owned_elsewhere = true
  sweep()
  d.owned_elsewhere = false
  d.resolved = root
  sweep()
  d.resolved = nil
  d.before_check = function()
    d.git = tree(root, "main") .. tree(path, "new")
  end
  sweep()
  t.eq({}, d.calls)
end)

t.it("fails closed on git errors and retries failed cleaners", function()
  local d = fixture()
  d.enable(7)
  local sweep = d.timers[60000]
  d.git_error = true
  sweep()
  t.eq({}, d.calls)
  d.git_error, d.fail = nil, true
  sweep()
  assert(d.notices[#d.notices]:find("Failed"))
  d.fail = false
  sweep()
  t.eq({ path, path }, d.calls)
end)

t.it("rejects paths resolved through the checkout and invalid inactivity thresholds", function()
  local d = fixture()
  assert(not pcall(naive.pack.add, module, { cleanup = { [root] = { command = { "./clean" } } } }))
  for _, days in ipairs { 0, -1, 0.5, "1" } do
    assert(not pcall(d.enable, days))
  end
  t.eq(nil, next(d.timers))
  t.eq(0, #naive.commands.complete("worktrees"))
  d.enable(7)
  assert(d.timers[60000])
end)

t.it("skips a checkout when a session resumes during inspection", function()
  local d = fixture()
  d.enable(7)
  d.before_check = function()
    d.old.updated_at = os.time() * 1000000
  end
  d.timers[60000]()
  t.eq({}, d.calls)
end)

t.it("confirms what each client saw, whatever others list since", function()
  local d = fixture()
  d.enable()
  local args = { root = root }
  local function list()
    return naive.bridge.call("worktrees.list", args).rows[1]
  end
  local function clean(row)
    return { naive.bridge.call("worktrees.clean", { root = root, snapshot = row.snapshot }) }
  end
  local stale = list()
  d.old.updated_at = d.old.updated_at - 1000000
  local fresh = list()
  t.eq({ 8, 8 }, { stale.days, fresh.days })
  t.eq({ nil, "Session activity changed" }, clean(stale))
  local inspected = naive.bridge.call("worktrees.inspect", { root = root, snapshot = stale.snapshot }).row
  t.eq({ "Activity changed", nil }, { inspected.state, inspected.days })
  t.eq({}, d.calls)
  t.eq({ true }, clean(fresh))
  t.eq({ path }, d.calls)

  d.git = tree(root, "main") .. tree(path, "new")
  t.eq({ nil, "Worktree changed" }, clean(fresh))
  t.eq(
    { nil, "Worktree changed" },
    { naive.bridge.call("worktrees.inspect", { root = root, snapshot = fresh.snapshot }) }
  )
  for _, snapshot in ipairs { "", "7", "{}" } do
    t.eq({ nil, "Worktree changed" }, clean { snapshot = snapshot })
  end
  t.eq({ nil, "Worktree changed" }, clean {})
  t.eq({ path }, d.calls)
end)

t.it("shows the guide without loading worktrees and enables inspection only once", function()
  local function entry()
    for _, plugin in ipairs(naive.pack.list()) do
      if plugin.module == module then
        return plugin
      end
    end
    error("Missing worktrees plugin")
  end
  assert(entry().readme:find(":worktrees size", 1, true))
  assert(not entry().enabled and not package.loaded[module])
  t.eq(0, #naive.commands.complete("worktrees"))
  local d = fixture()
  require(module).setup()
  assert(entry().enabled)
  naive.pack.add(module)
  t.eq(1, #naive.commands.complete("worktrees"))
  t.eq(nil, next(d.timers))
end)
