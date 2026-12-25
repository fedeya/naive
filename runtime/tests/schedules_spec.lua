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
  naive.sessions.follow_up = function(_, text) sent[#sent + 1] = text end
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

t.it("rejects unclear, frequent and excessive schedules", function()
  local session = fixture()
  for _, args in ipairs({
    {}, { every_minutes = 10, time = "10:00" }, { every_minutes = 1 }, { time = "25:00" }, { time = "9" },
    { every_minutes = 10, days = { 1 } }, { time = "10:00", days = { 8 } },
    { run_at = "tomorrow" }, { run_at = "2026-03-02 11:00" },
  }) do
    args.prompt = "Check"
    assert(not pcall(schedules.add, ctx, args), naive.json.encode(args))
  end
  assert(not pcall(schedules.add, ctx, { prompt = ("x"):rep(schedules.max_bytes + 1), every_minutes = 10 }))
  for _ = 1, schedules.max_schedules do schedules.add(ctx, { prompt = "Check", every_minutes = 10 }) end
  assert(not pcall(schedules.add, ctx, { prompt = "Check", every_minutes = 10 }))
  session.links = { ["naive:depth"] = "1" }
  assert(not pcall(schedules.add, ctx, { prompt = "Check", every_minutes = 10 }))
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
