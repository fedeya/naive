local t = require("test")
local schedules = require("naive.schedules")
local prompts = require("naive.scheduled_prompts")
local pull_request = require("naive.waits.pull_request")
local turns = require("naive.waits.session")

local ctx = { session = 1 }
local function at(hour, min) return os.time({ year = 2026, month = 3, day = 2, hour = hour, min = min or 0 }) end

local function world()
  local real, now, timers, sent = os.time, at(12), {}, {}
  os.time = function(date) return date and real(date) or now end
  local session = { id = 1, uuid = "self", links = {}, stage = "active", busy = false, title = "Work" }
  local sessions = { session, { id = 2, uuid = "other", links = {}, title = "Parser", busy = true, status = "working" } }
  naive.sessions.list = t.session_list(sessions)
  naive.sessions.turns = function() return {} end
  naive.sessions.load = function() end
  naive.sessions.set_link = function(_, key, value) session.links[key] = value end
  naive.sessions.follow_up = function(_, text, opts)
    sent[#sent + 1] = text
    sent.origin = opts.origin
  end
  local gh = { state = "OPEN", calls = 0, notices = {} }
  naive.defer = function(_, fn, keep)
    for i, timer in ipairs(timers) do
      if timer.fn == fn then table.remove(timers, i) break end
    end
    timers[#timers + 1] = { fn = fn, keep = keep }
  end
  function gh.held()
    for _, timer in ipairs(timers) do
      if timer.keep then return true end
    end
    return false
  end
  naive.system = function(argv, _, done)
    t.eq({ "gh", "auth", "token", "--hostname", "github.com" }, argv)
    done({ code = 0, stdout = "test-token" })
  end
  naive.net.request = function(url, opts, done)
    t.eq("https://api.github.com/graphql", url)
    local vars = naive.json.decode(opts.body).variables
    gh.calls = gh.calls + 1
    gh.url = "https://github.com/" .. vars.owner .. "/" .. vars.name .. "/pull/" .. vars.number
    if gh.fail then return done({ error = gh.fail }) end
    local reply = { data = { repository = { pullRequest = { state = gh.state } } } }
    done({ status = 200, body = naive.json.encode(reply) })
  end
  naive.notify = function(text) table.insert(gh.notices, text) end
  return session, sent, function(time)
    now = time or now
    for _ = 1, 3 do
      local due = timers
      timers = {}
      for _, timer in ipairs(due) do timer.fn() end
    end
    return #timers
  end, sessions, gh
end

local function label(sent)
  return naive.transcript.items.prompt({ status = "completed", data = { origin = sent.origin } },
    { width = 80, text = function() return sent[#sent] end })[1].summary[2].text
end

t.it("waits for a pull request and says how it ended", function()
  local session, sent, pass, _, gh = world()
  local url = "https://github.com/owner/project/pull/130"
  assert(not pcall(pull_request.wait, "#12"))
  local item = prompts.add(ctx, { prompt = "Rebase and continue" }, pull_request.wait(url))
  t.eq({ "when " .. url .. " merges or closes", nil }, { item.when, item.next_run })
  assert(item.next:find("Do not poll", 1, true))
  t.eq({ "waits #130", true, false }, {
    schedules.label(session), pull_request.awaits(session, (url:gsub("owner", "Owner"))), pull_request.awaits(session, url .. "1"),
  })
  pass()
  t.eq({ 0, 1, url, true }, { #sent, gh.calls, gh.url, gh.held() })
  pass(at(12, 0) + 30)
  t.eq(1, gh.calls)
  session.busy, gh.state = true, "MERGED"
  pass(at(12, 1))
  t.eq({ 0, 2, "" }, { #sent, gh.calls, schedules.label(session) })
  session.busy = false
  pass()
  assert(sent[1]:find("scheduled prompt 1. " .. url .. " was merged.\n\nRebase and continue", 1, true), sent[1])
  t.eq({ 1, "#130 merged  ", nil }, { #sent, label(sent), next(session.links) })

  prompts.add(ctx, { prompt = "Tell the user" }, pull_request.wait(url))
  pull_request.resolved(url, false)
  pass()
  assert(sent[2]:find(url .. " was closed without merging.\n\nTell the user", 1, true), sent[2])
  t.eq("#130 closed  ", label(sent))
end)

t.it("reports a pull request that it cannot read and stops holding the workspace", function()
  local _, sent, pass, _, gh = world()
  gh.fail = "no pull requests found"
  prompts.add(ctx, { prompt = "Continue" }, pull_request.wait("https://github.com/owner/project/pull/7"))
  for minute = 0, 1 do
    pass(at(12, minute))
    t.eq({ true, 0, nil }, { gh.held(), #gh.notices, prompts.show(ctx).schedules[1].problem })
  end
  pass(at(12, 2))
  t.eq({ false, "Cannot check https://github.com/owner/project/pull/7 · no pull requests found" }, { gh.held(), gh.notices[1] })
  t.eq("no pull requests found", prompts.show(ctx).schedules[1].problem)
  pass(at(12, 3))
  gh.fail, gh.state = nil, "CLOSED"
  pass(at(12, 4))
  t.eq({ 1, 1 }, { #sent, #gh.notices })
end)

t.it("waits for a turn of another session", function()
  local session, sent, pass, sessions = world()
  assert(not pcall(turns.wait, "self", 1))
  assert(not pcall(turns.wait, "missing", 1))
  local wait, note = turns.wait("other", 1)
  local item = prompts.add(ctx, { prompt = "Continue" }, wait)
  t.eq({ 'when "Parser" (session_id other) finishes a turn', nil, "waits Parser" },
    { item.when, note, schedules.label(session) })
  pass()
  sessions[3] = { id = 3, parent = 2, links = { ["naive:report"] = "pending" } }
  turns.finished(sessions[2], "completed")
  pass()
  t.eq(0, #sent)
  sessions[3] = nil
  sessions[2].background = 1
  turns.finished(sessions[2], "failed")
  pass()
  local intro = 'scheduled prompt 1. Session "Parser" (session_id other) finished its turn: failed, '
    .. "with background work still running.\n\nContinue"
  assert(sent[1]:find(intro, 1, true), sent[1])
  t.eq({ 1, "Parser · failed  ", nil }, { #sent, label(sent), next(session.links) })
end)

t.it("notices a turn that ended or a session that went away without an event", function()
  local session, sent, pass, sessions = world()
  prompts.add(ctx, { prompt = "First" }, (turns.wait("other", 1)))
  sessions[2].busy, sessions[2].status = false, "done"
  turns.check()
  pass()
  assert(sent[1]:find("finished its turn: completed.\n\nFirst", 1, true), sent[1])
  local idle, note = turns.wait("other", 1)
  prompts.add(ctx, { prompt = "Second" }, idle)
  assert(note:find("idle now", 1, true))
  turns.check()
  t.eq({ 0, 1 }, { pass(at(12, 5)), #sent })
  turns.finished(sessions[2], "interrupted")
  pass()
  assert(sent[2]:find("finished its turn: interrupted.\n\nSecond", 1, true), sent[2])
  prompts.add(ctx, { prompt = "Third" }, (turns.wait("other", 1)))
  sessions[2] = nil
  turns.check()
  pass()
  assert(sent[3]:find('Session "Parser" (session_id other) no longer exists.\n\nThird', 1, true), sent[3])
  t.eq({ 3, "Parser · deleted  ", nil }, { #sent, label(sent), next(session.links) })
end)

t.it("lets schedule_prompt choose one time or one thing to wait for", function()
  local session = world()
  session.cwd = "/work"
  local function call(args)
    args.prompt = "Check"
    return pcall(require("naive.tools").call, session, nil, "schedule_prompt", args)
  end
  local url = "https://github.com/owner/project/pull/12"
  for _, args in ipairs({
    {}, { pull_request = url, every_minutes = 5 }, { pull_request = url, session_id = "other" },
    { session_id = "other", days = { 1 } }, { session_id = "missing" }, { pull_request = 12 },
  }) do
    assert(not call(args), naive.json.encode(args))
  end
  t.eq(nil, next(session.links))
  for _, args in ipairs({ { pull_request = url }, { session_id = "other" }, { every_minutes = 5 } }) do
    assert(call(args))
  end
  t.eq({ "every 5 minutes", "when " .. url .. " merges or closes", 'when "Parser" (session_id other) finishes a turn' }, {
    prompts.show(ctx).schedules[1].when, prompts.show(ctx).schedules[2].when, prompts.show(ctx).schedules[3].when,
  })
end)

t.it("tells any action what happened to the pull request or the session", function()
  local _, _, pass, sessions = world()
  local events = {}
  schedules.register("record", { run = function(entry) events[#events + 1] = entry.event end })
  local url = "https://github.com/owner/project/pull/9"
  schedules.add(1, { action = "record", wait = pull_request.wait(url) })
  schedules.add(1, { action = "record", wait = (turns.wait("other")) })
  pull_request.resolved(url, true)
  turns.finished(sessions[2], "completed")
  pass()
  pass()
  t.eq({ url, true, "#9 merged" }, { events[1].url, events[1].merged, events[1].label })
  t.eq({ "other", "completed", "Parser · completed" }, { events[2].session_id, events[2].outcome, events[2].label })
end)

t.it("clears a reported failure after a successful lookup and releases the next timer", function()
  local _, _, pass, _, gh = world()
  local cancelled = {}
  local stub <close> = t.stub(naive, { cancel_timer = function(fn) cancelled[fn] = true end })
  gh.fail = "offline"
  prompts.add(ctx, { prompt = "Continue" }, pull_request.wait("https://github.com/owner/project/pull/7"))
  for minute = 0, 3 do pass(at(12, minute)) end
  t.eq({ 1, "offline", false }, { #gh.notices, prompts.show(ctx).schedules[1].problem, gh.held() })
  gh.fail = nil
  pass(at(12, 4))
  t.eq(nil, prompts.show(ctx).schedules[1].problem)
  assert(gh.held())
  cancelled = {}
  naive.scope("waits.poll:pull_request", { clear = true }):close()
  assert(next(cancelled))
  pass(at(12, 5))
  t.eq(5, gh.calls)
end)

t.it("serializes unique URLs and ignores an outstanding lookup after scope clear", function()
  local session, _, pass = world()
  local requests = {}
  local stub <close> = t.stub(require("naive.github.api"), {
    pull = function(url, done) requests[#requests + 1] = { url = url, done = done } end,
  })
  local prefix = "https://github.com/owner/project/pull/"
  for _, id in ipairs { "2", "1", "1", "3" } do
    prompts.add(ctx, { prompt = "Continue" }, pull_request.wait(prefix .. id))
  end
  pass()
  t.eq(1, #requests)
  t.eq(prefix .. "1", requests[1].url)
  pass(at(12, 2))
  t.eq(1, #requests)
  requests[1].done({ state = "OPEN" })
  t.eq(prefix .. "2", requests[2].url)
  naive.scope("waits.poll:pull_request", { clear = true }):close()
  requests[2].done({ state = "MERGED" })
  pass(at(12, 3))
  t.eq(2, #requests)
  assert(pull_request.awaits(session, prefix .. "2"))
end)

t.it("does not hold the daemon for immediate or delayed wakes while polling is disabled", function()
  local _, _, _, _, gh = world()
  local poll = require("naive.waits.poll").new("test", function() return 60 end, function() return nil end)
  for _, option in ipairs { "github", "schedules" } do
    local previous = naive.g[option]
    naive.g[option] = false
    poll.soon(0)
    poll.soon(30)
    assert(not gh.held(), option .. " is disabled")
    naive.g[option] = previous
  end
  poll.soon(30)
  assert(gh.held())
end)

t.it("describes both GitHub pollers for startup and session entry in :events", function()
  local rows = {}
  local stub <close> = t.stub(naive.ui, {
    select = function(entries, opts)
      for _, entry in ipairs(entries) do
        local name, detail = opts.format_item(entry)
        rows[name .. " " .. detail] = true
      end
    end,
  })
  require("naive.events").show()
  for _, name in ipairs { "workspace.daemon_ready", "workspace.active_session" } do
    assert(rows[name .. " waits.poll:pull_request · Check the pull requests that schedules wait for"], name)
    assert(rows[name .. " waits.poll:activity · Check the pull requests that sessions watch"], name)
  end
end)

t.it("keeps a single pull request poller and registered actions across reloads", function()
  local _, sent, pass, _, gh = world()
  package.loaded["naive.waits.pull_request"] = nil
  local waits = require("naive.waits.pull_request")
  package.loaded["naive.schedules"] = nil
  local reloaded = require("naive.schedules")
  gh.state = "MERGED"
  reloaded.add(1, { action = "prompt", args = { prompt = "Continue" },
    wait = waits.wait("https://github.com/owner/project/pull/7") })
  pass()
  pass()
  t.eq({ 1, 1 }, { gh.calls, #sent })
end)

t.it("replaces bridge handlers when modules are sourced again", function()
  for _, name in ipairs({ "recap", "projects", "checkouts", "github", "tools" }) do
    local module = "naive." .. name
    require(module)
    package.loaded[module] = nil
    require(module)
  end
end)
