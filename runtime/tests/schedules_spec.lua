local t = require("test")
local schedules = require("naive.schedules")

local ctx = { session = 1 }
local function at(hour, min, day) return os.time({ year = 2026, month = 3, day = day or 2, hour = hour, min = min or 0 }) end

-- Monday 2026-03-02 at noon, with timers that only run on demand.
local function fixture()
  local real, now, timers, sent = os.time, at(12), {}, {}
  os.time = function(date) return date and real(date) or now end
  local session = { id = 1, links = {}, stage = "active", busy = false, title = "Work" }
  naive.sessions.list = function() return { session } end
  naive.sessions.turns = function() return {} end
  naive.sessions.set_link = function(_, key, value) session.links[key] = value end
  naive.sessions.follow_up = function(_, text, opts)
    sent[#sent + 1] = text
    sent.origin = opts.origin
  end
  naive.defer = function(_, fn) timers[#timers + 1] = fn end
  return session, sent, function(time)
    now = time or now
    -- Each pass arms the next one, so only run what is due now.
    for _ = 1, 3 do
      local due = timers
      timers = {}
      for _, fn in ipairs(due) do fn() end
    end
    return #timers
  end
end

t.it("finds the next local run and skips the ones that were missed", function()
  t.eq(at(13), schedules.after({ time = "13:00" }, at(12)))
  t.eq(at(12, 0, 3), schedules.after({ time = "12:00" }, at(12)))
  t.eq(at(9, 0, 6), schedules.after({ time = "09:00", days = { 5 } }, at(12)))
  t.eq(at(9, 0, 9), schedules.after({ time = "09:00", days = { 1 } }, at(12)))
  t.eq(at(12, 30), schedules.after({ every = 30 }, at(12)))
  t.eq(at(12, 30), schedules.after({ every = 30, next = at(9) }, at(12)))
  t.eq(nil, schedules.after({}, at(12)))
end)

t.it("rejects unclear schedules", function()
  fixture()
  for _, args in ipairs({
    {}, { every_minutes = 10, time = "10:00" }, { every_minutes = 0 }, { time = "25:00" }, { time = "9" },
    { every_minutes = 10, days = { 1 } }, { time = "10:00", days = { 8 } },
    { run_at = "tomorrow" }, { run_at = "2026-03-02 11:00" },
  }) do
    args.prompt = "Check"
    assert(not pcall(schedules.add, ctx, args), naive.json.encode(args))
  end
end)

t.it("runs once per due time, waits for the turn and stops with the session", function()
  local session, sent, pass = fixture()
  local item = schedules.add(ctx, { prompt = "Check CI", every_minutes = 10 })
  t.eq("2026-03-02 12:10", item.next_run)
  pass()
  t.eq(0, #sent)
  session.busy = true
  pass(at(12, 11))
  t.eq(0, #sent)
  session.busy = false
  pass()
  t.eq(1, #sent)
  assert(sent[1]:find("scheduled prompt 1.\n\nCheck CI", 1, true), sent[1])
  local row = naive.transcript.items.prompt({ status = "completed", data = { origin = sent.origin } },
    { width = 80, text = function() return sent[1] end })[1]
  t.eq({ "Check CI", "Check CI" }, { row.summary[3].text, row.children[1].text })
  t.eq("2026-03-02 12:20", schedules.show(ctx).schedules[1].next_run)
  session.stage = "settled"
  pass(at(15))
  t.eq(1, #sent)
  session.stage = "active"
  pass()
  t.eq(2, #sent)
  schedules.cancel(ctx, { schedule_id = item.schedule_id })
  t.eq(0, #schedules.show(ctx).schedules)
  assert(not pcall(schedules.cancel, ctx, { schedule_id = item.schedule_id }))
  t.eq(0, pass(at(18)))
  t.eq(2, #sent)
end)

t.it("forgets a schedule after its only run", function()
  local session, sent, pass = fixture()
  schedules.add(ctx, { prompt = "Remind me", run_at = "2026-03-02 12:30" })
  pass(at(12, 30))
  t.eq({ 1, nil }, { #sent, next(session.links) })
end)

t.it("holds a prompt for a trigger that a plugin adds", function()
  local session, sent, pass = fixture()
  local looks = {}
  schedules.triggers.build = {
    argument = "Run once when this build ends.",
    start = function(_, target)
      assert(target ~= "none", "Unknown build")
      return { key = target, name = "build " .. target, note = "Builds take a while." }
    end,
    describe = function(item, ids) return "when " .. (ids and item.key or item.name) .. " ends" end,
    problem = function(item) return item.state and "stuck" or nil end,
    watch = function(waits)
      looks[#looks + 1] = #waits
      -- Remember something across restarts.
      if not waits[1].state then
        waits[1].state = { seen = true }
        schedules.save(waits[1].session.id, waits[1])
      end
      return 30, false
    end,
  }
  schedules.triggers.broken = {
    describe = function() return "never" end,
    watch = function() error("boom") end,
  }
  local notices = {}
  naive.notify = function(text) notices[#notices + 1] = text end

  for _, args in ipairs({ { build = "none" }, { build = "app", time = "10:00" } }) do
    args.prompt = "Check"
    assert(not pcall(schedules.add, ctx, args), naive.json.encode(args))
  end
  local item = schedules.add(ctx, { prompt = "Deploy", build = "app" })
  t.eq({ "when app ends", nil, "Builds take a while." }, { item.when, item.next_run, item.note })
  assert(item.next:find("Do not poll", 1, true))
  -- A plugin can also start a wait from its own tool, without an argument.
  schedules.wait(1, { prompt = "Tell the user", on = "broken", key = "x" })
  t.eq("waits build app +1", schedules.label(session))
  pass()
  t.eq({ 0, "stuck", 1 }, { #sent, schedules.show(ctx).schedules[1].problem, looks[1] })
  -- A trigger that fails says so once and leaves the others alone.
  pass()
  t.eq({ 1, "Schedule trigger broken failed" }, { #notices, notices[1]:match("^[%a ]+ failed") })

  t.eq({ 0, 1 }, { schedules.happened("build", "other", "No."), schedules.happened("build", "app", "It passed.", "app passed") })
  session.busy = true
  pass()
  t.eq({ 0, "waits x" }, { #sent, schedules.label(session) })
  session.busy = false
  pass()
  assert(sent[1]:find("scheduled prompt 1. It passed.\n\nDeploy", 1, true), sent[1])
  local row = naive.transcript.items.prompt({ status = "completed", data = { origin = sent.origin } },
    { width = 80, text = function() return sent[1] end })[1]
  t.eq({ "app passed  ", "Deploy" }, { row.summary[2].text, row.summary[3].text })
  -- Without its plugin a wait stays listed and can be deleted.
  schedules.triggers.broken = nil
  t.eq("when x happens", schedules.show(ctx).schedules[1].when)
end)
