local t = require("test")
local schedules = require("naive.schedules")
local prompts = require("naive.scheduled_prompts")

local ctx = { session = 1 }
local function at(hour, min) return os.time({ year = 2026, month = 3, day = 2, hour = hour, min = min or 0 }) end

-- Monday 2026-03-02 at noon, with timers that only run on demand.
local function fixture()
  local real, now, timers, sent = os.time, at(12), {}, {}
  os.time = function(date) return date and real(date) or now end
  local session = { id = 1, links = {}, stage = "active", busy = false, title = "Work" }
  naive.sessions.list = function() return { session } end
  naive.sessions.turns = function() return not sent.unloaded and {} or nil end
  naive.sessions.load = function() end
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

local function row(sent)
  return naive.transcript.items.prompt({ status = "completed", data = { origin = sent.origin } },
    { width = 80, text = function() return sent[#sent] end })[1]
end

t.it("rejects unclear schedules", function()
  local session = fixture()
  for _, args in ipairs({
    {}, { every_minutes = 10, time = "10:00" }, { every_minutes = 0 }, { time = "25:00" }, { time = "9" },
    { every_minutes = 10, days = { 1 } }, { time = "10:00", days = { 8 } },
    { run_at = "tomorrow" }, { run_at = "2026-03-02 11:00" },
  }) do
    args.prompt = "Check"
    assert(not pcall(prompts.add, ctx, args), naive.json.encode(args))
  end
  assert(not pcall(prompts.add, ctx, { prompt = "Check", every_minutes = 5 }, { on = "build", key = "app" }))
  t.eq(nil, next(session.links))
end)

t.it("sends the prompt once per due time, waits for the turn and stops with the session", function()
  local session, sent, pass = fixture()
  local item = prompts.add(ctx, { prompt = "Check CI", every_minutes = 10 })
  t.eq({ "Check CI", "every 10 minutes", "2026-03-02 12:10", nil }, { item.prompt, item.when, item.next_run, item.next })
  pass()
  t.eq(0, #sent)
  session.busy = true
  pass(at(12, 11))
  t.eq(0, #sent)
  session.busy = false
  pass()
  t.eq(1, #sent)
  assert(sent[1]:find("scheduled prompt 1.\n\nCheck CI", 1, true), sent[1])
  t.eq({ "Scheduled  ", "Check CI", "Check CI" }, { row(sent).summary[2].text, row(sent).summary[3].text, row(sent).children[1].text })
  t.eq("2026-03-02 12:20", prompts.show(ctx).schedules[1].next_run)
  -- A conversation that cannot load yet keeps its run for later.
  sent.unloaded = true
  pass(at(12, 20))
  sent.unloaded = false
  pass(at(12, 24))
  t.eq(1, #sent)
  pass(at(12, 25))
  t.eq(2, #sent)
  session.stage = "settled"
  pass(at(15))
  t.eq(2, #sent)
  session.stage = "active"
  pass()
  t.eq(3, #sent)
  prompts.cancel(ctx, { schedule_id = item.schedule_id })
  t.eq(0, #prompts.show(ctx).schedules)
  assert(not pcall(prompts.cancel, ctx, { schedule_id = item.schedule_id }))
  t.eq(0, pass(at(18)))
  t.eq(3, #sent)
end)

t.it("forgets a prompt after its only run and says what it waited for", function()
  local session, sent, pass = fixture()
  prompts.add(ctx, { prompt = "Remind me", run_at = "2026-03-02 12:30" })
  pass(at(12, 30))
  t.eq({ 1, nil }, { #sent, next(session.links) })

  local item = prompts.add(ctx, { prompt = "Deploy" }, { on = "build", key = "app", when = "when the build of app ends" })
  t.eq({ "when the build of app ends", nil }, { item.when, item.next_run })
  assert(item.next:find("Do not poll", 1, true))
  schedules.happened("build", "app", { text = "The build of app passed.", label = "app passed" })
  pass()
  assert(sent[2]:find("scheduled prompt 1. The build of app passed.\n\nDeploy", 1, true), sent[2])
  t.eq({ "app passed  ", "Deploy", nil }, { row(sent).summary[2].text, row(sent).summary[3].text, next(session.links) })
end)

t.it("keeps the prompts that were scheduled before there were actions", function()
  local session, sent, pass = fixture()
  session.links["naive:schedule:2"] = naive.json.encode({ prompt = "Check CI", every = 10, next = at(12, 10) })
  t.eq({ "Check CI", "every 10 minutes" }, { prompts.show(ctx).schedules[1].prompt, prompts.show(ctx).schedules[1].when })
  -- A plugin's schedule in the same session says what it does instead.
  schedules.register("note", { run = function() end, describe = function(entry) return "Note " .. entry.args.text end })
  schedules.add(1, { action = "note", args = { text = "Stand-up" }, time = "13:00" })
  local other = prompts.show(ctx).schedules[2]
  t.eq({ "note", "Note Stand-up", nil }, { other.action, other.what, other.prompt })
  pass(at(12, 10))
  assert(sent[1]:find("scheduled prompt 2.\n\nCheck CI", 1, true), sent[1])
  -- It is saved the way schedules are now.
  t.eq({ "prompt", "Check CI" }, { naive.json.decode(session.links["naive:schedule:2"]).action,
    naive.json.decode(session.links["naive:schedule:2"]).args.prompt })
end)
