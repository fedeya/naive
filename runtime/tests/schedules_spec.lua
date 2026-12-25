local t = require("test")
local schedules = require("naive.schedules")

local function at(hour, min, day) return os.time({ year = 2026, month = 3, day = day or 2, hour = hour, min = min or 0 }) end

-- Monday 2026-03-02 at noon, with timers that only run on demand, and an
-- action that a plugin could register.
local function fixture()
  local real, now, timers, ran = os.time, at(12), {}, {}
  os.time = function(date) return date and real(date) or now end
  local session = { id = 1, links = {}, stage = "active", busy = false, title = "Work" }
  naive.sessions.list = function() return { session } end
  naive.sessions.set_link = function(_, key, value) session.links[key] = value end
  naive.defer = function(_, fn) timers[#timers + 1] = fn end
  schedules.register("note", {
    run = function(entry, owner)
      ran[#ran + 1] = { text = entry.args.text, event = entry.event, owner = owner.id }
      if ran.again then
        local seconds = ran.again
        ran.again = nil
        return seconds
      end
    end,
    ready = function() return not ran.blocked end,
    describe = function(entry) return "Note " .. entry.args.text end,
  })
  return session, ran, function(time)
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
  local session = fixture()
  for _, spec in ipairs({
    {}, { every = 10, time = "10:00" }, { every = 0 }, { time = "25:00" }, { time = "9" },
    { every = 10, days = { 1 } }, { time = "10:00", days = { 8 } }, { at = at(11) },
    { wait = { on = "build" } }, { every = 10, wait = { on = "build", key = "app" } }, { every = 10, action = "missing" },
  }) do
    spec.action = spec.action or "note"
    assert(not pcall(schedules.add, 1, spec), naive.json.encode(spec))
  end
  assert(not pcall(schedules.add, 9, { action = "note", every = 10 }))
  assert(not pcall(schedules.register, "broken", {}))
  t.eq(nil, next(session.links))
end)

t.it("runs an action once per due time, when it is ready and its session is open", function()
  local session, ran, pass = fixture()
  local entry = schedules.add(1, { action = "note", args = { text = "CI" }, every = 10 })
  t.eq({ "1", "Note CI", "every 10 minutes", "2026-03-02 12:10" }, {
    entry.id, schedules.describe(entry).what, schedules.describe(entry).when, schedules.describe(entry).next_run,
  })
  pass()
  t.eq(0, #ran)
  ran.blocked = true
  pass(at(12, 11))
  t.eq(0, #ran)
  ran.blocked = false
  pass()
  t.eq({ 1, "CI", 1 }, { #ran, ran[1].text, ran[1].owner })
  t.eq("2026-03-02 12:20", schedules.describe(schedules.list(session)[1]).next_run)
  -- A run that could not happen yet stays due without losing its place.
  ran.again = 30
  pass(at(12, 20))
  t.eq(2, #ran)
  pass()
  t.eq(2, #ran)
  pass(at(12, 21))
  t.eq(3, #ran)
  session.stage = "settled"
  pass(at(15))
  t.eq(3, #ran)
  -- A plugin decides what pauses the schedules of a session.
  local paused = schedules.paused
  schedules.paused = function() return false end
  pass()
  t.eq(4, #ran)
  schedules.paused = paused
  t.eq({ true, false, 0 }, { schedules.cancel(1, entry.id), schedules.cancel(1, entry.id), #schedules.list(session) })
  t.eq(0, pass(at(18)))
  t.eq(4, #ran)
end)

t.it("forgets a schedule after its only run", function()
  local session, ran, pass = fixture()
  schedules.add(1, { action = "note", args = { text = "Once" }, at = at(12, 30) })
  schedules.add(1, { action = "note", args = { text = "Daily" }, time = "12:30", days = {} })
  t.eq({ "once", "daily at 12:30" }, { schedules.describe(schedules.list(session)[1]).when, schedules.describe(schedules.list(session)[2]).when })
  pass(at(12, 30))
  pass()
  t.eq({ 2, 1, "2026-03-03 12:30" }, { #ran, #schedules.list(session), schedules.describe(schedules.list(session)[1]).next_run })
end)

t.it("holds a schedule until a plugin reports what it waits for", function()
  local session, ran, pass = fixture()
  local entry = schedules.add(1, {
    action = "note", args = { text = "Deploy" },
    wait = { on = "build", key = "app", name = "build app", when = "when the build of app ends" },
  })
  t.eq({ "when the build of app ends", nil }, { schedules.describe(entry).when, schedules.describe(entry).next_run })
  schedules.add(1, { action = "note", args = { text = "Publish" }, wait = { on = "build", key = "docs" } })
  t.eq({ "waits build app +1", "when docs happens" }, {
    schedules.label(session), schedules.describe(schedules.list(session)[2]).when,
  })
  -- Nothing runs or keeps a timer while it waits.
  t.eq({ 0, 0 }, { pass(at(18)), #ran })

  -- The plugin finds its waits, remembers what it needs and says why one is stuck.
  local waiting = schedules.waiting("build")
  t.eq({ 2, "app", session, 0 }, { #waiting, waiting[1].wait.key, waiting[1].session, #schedules.waiting("other") })
  waiting[1].wait.state, waiting[1].wait.problem = { seen = true }, "The server is down"
  schedules.save(1, waiting[1])
  local saved = schedules.waiting("build")[1]
  t.eq({ true, "The server is down" }, { saved.wait.state.seen, schedules.describe(saved).problem })
  session.stage = "settled"
  t.eq(0, #schedules.waiting("build"))

  -- What happened reaches a settled session too, and its action receives it once the session is open.
  t.eq({ 0, 1 }, { schedules.happened("build", "other"), schedules.happened("build", "app", { result = "passed" }) })
  pass()
  t.eq({ 0, "waits docs" }, { #ran, schedules.label(session) })
  session.stage = "active"
  pass()
  t.eq({ 1, "Deploy", "passed" }, { #ran, ran[1].text, ran[1].event.result })
  t.eq(1, schedules.happened("build", function(other, owner) return other.wait.key == "docs" and owner == session end))
  pass()
  t.eq({ 2, nil }, { #ran, next(session.links) })
end)

t.it("keeps a schedule whose plugin is gone until its action registers again", function()
  local session, ran, pass = fixture()
  session.links["naive:schedule:4"] = naive.json.encode({ action = "later", args = { text = "Back" }, next = at(11) })
  t.eq({ "later", "once" }, { schedules.describe(schedules.list(session)[1]).what, schedules.describe(schedules.list(session)[1]).when })
  schedules.check()
  t.eq(0, pass())
  schedules.register("later", { run = function(entry) ran[#ran + 1] = entry.args.text end })
  schedules.check()
  pass()
  t.eq({ "Back", nil }, { ran[1], next(session.links) })
end)
