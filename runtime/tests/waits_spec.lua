local t = require("test")
local schedules = require("naive.schedules")
local pull_request = require("naive.waits.pull_request")
local turns = require("naive.waits.session")

local ctx = { session = 1 }
local function at(hour, min) return os.time({ year = 2026, month = 3, day = 2, hour = hour, min = min or 0 }) end

-- Monday 2026-03-02 at noon, with timers that only run on demand. A second
-- session to wait for and a pull request whose state the test chooses.
local function world()
  local real, now, timers, sent = os.time, at(12), {}, {}
  os.time = function(date) return date and real(date) or now end
  local session = { id = 1, uuid = "self", links = {}, stage = "active", busy = false, title = "Work" }
  local sessions = { session, { id = 2, uuid = "other", links = {}, title = "Parser", busy = true, status = "working" } }
  naive.sessions.list = function() return sessions end
  naive.sessions.turns = function() return {} end
  naive.sessions.set_link = function(_, key, value) session.links[key] = value end
  naive.sessions.follow_up = function(_, text, opts)
    sent[#sent + 1] = text
    sent.origin = opts.origin
  end
  local gh = { state = "OPEN", calls = 0, notices = {} }
  naive.defer = function(_, fn, keep)
    gh.keep = keep
    timers[#timers + 1] = fn
  end
  naive.system = function(argv, _, done)
    gh.calls, gh.url = gh.calls + 1, argv[4]
    done(gh.fail and { code = 1, stdout = "", stderr = gh.fail .. "\nmore" }
      or { code = 0, stdout = gh.state .. "\n", stderr = "" })
  end
  naive.notify = function(text) table.insert(gh.notices, text) end
  return session, sent, function(time)
    now = time or now
    -- Each pass arms the next one, so only run what is due now.
    for _ = 1, 3 do
      local due = timers
      timers = {}
      for _, fn in ipairs(due) do fn() end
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
  for _, args in ipairs({ { pull_request = "#12" }, { pull_request = url, every_minutes = 5 }, { session_id = "missing" } }) do
    args.prompt = "Check"
    assert(not pcall(schedules.add, ctx, args), naive.json.encode(args))
  end
  local item = schedules.add(ctx, { prompt = "Rebase and continue", pull_request = url })
  t.eq({ "when " .. url .. " merges or closes", nil }, { item.when, item.next_run })
  assert(item.next:find("Do not poll", 1, true))
  t.eq({ "waits #130", true, false }, {
    schedules.label(session), pull_request.awaits(session, (url:gsub("owner", "Owner"))), pull_request.awaits(session, url .. "1"),
  })
  -- The first lookup does not wait for the interval. The next ones do.
  pass()
  t.eq({ 0, 1, url, true }, { #sent, gh.calls, gh.url, gh.keep })
  pass(at(12, 0) + 30)
  t.eq(1, gh.calls)
  session.busy, gh.state = true, "MERGED"
  pass(at(12, 1))
  t.eq({ 0, 2, "" }, { #sent, gh.calls, schedules.label(session) })
  session.busy = false
  pass()
  assert(sent[1]:find("scheduled prompt 1. " .. url .. " was merged.\n\nRebase and continue", 1, true), sent[1])
  t.eq({ 1, "#130 merged  ", nil }, { #sent, label(sent), next(session.links) })

  -- The session that owns a pull request can hear of its end first.
  schedules.add(ctx, { prompt = "Tell the user", pull_request = url })
  pull_request.resolved(url, false)
  pass()
  assert(sent[2]:find(url .. " was closed without merging.\n\nTell the user", 1, true), sent[2])
  t.eq("#130 closed  ", label(sent))
end)

t.it("reports a pull request that it cannot read and stops holding the workspace", function()
  local _, sent, pass, _, gh = world()
  gh.fail = "no pull requests found"
  schedules.add(ctx, { prompt = "Continue", pull_request = "https://github.com/owner/project/pull/7" })
  for minute = 0, 1 do
    pass(at(12, minute))
    t.eq({ true, 0 }, { gh.keep, #gh.notices })
  end
  pass(at(12, 2))
  t.eq({ false, "Cannot check https://github.com/owner/project/pull/7 · no pull requests found" }, { gh.keep, gh.notices[1] })
  t.eq("no pull requests found", schedules.show(ctx).schedules[1].problem)
  pass(at(12, 3))
  gh.fail, gh.state = nil, "CLOSED"
  pass(at(12, 4))
  t.eq({ 1, 1 }, { #sent, #gh.notices })
end)

t.it("waits for a turn of another session", function()
  local session, sent, pass, sessions = world()
  assert(not pcall(schedules.add, ctx, { prompt = "Continue", session_id = "self" }))
  local item = schedules.add(ctx, { prompt = "Continue", session_id = "other" })
  t.eq({ "when session other finishes a turn", nil, "waits Parser" }, { item.when, item.note, schedules.label(session) })
  pass()
  -- A session that delegated gets another turn with the results.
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
  schedules.add(ctx, { prompt = "First", session_id = "other" })
  sessions[2].busy, sessions[2].status = false, "done"
  pass()
  assert(sent[1]:find("finished its turn: completed.\n\nFirst", 1, true), sent[1])
  -- An idle session has no turn to follow, so only its next one counts.
  local idle = schedules.add(ctx, { prompt = "Second", session_id = "other" })
  assert(idle.note:find("idle now", 1, true))
  t.eq({ 0, 1 }, { pass(at(12, 5)), #sent })
  turns.finished(sessions[2], "interrupted")
  pass()
  assert(sent[2]:find("finished its turn: interrupted.\n\nSecond", 1, true), sent[2])
  schedules.add(ctx, { prompt = "Third", session_id = "other" })
  sessions[2] = nil
  pass()
  assert(sent[3]:find('Session "Parser" (session_id other) no longer exists.\n\nThird', 1, true), sent[3])
  t.eq({ 3, "Parser · deleted  ", nil }, { #sent, label(sent), next(session.links) })
end)
