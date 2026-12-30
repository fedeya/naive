local t = require("test")
local recap = require("naive.recap")
local queue, timers, questions, cancelled = {}, {}, {}, {}
naive.g.titles = false
naive.defer = function(ms, callback)
  if ms == 0 then queue[#queue + 1] = callback end
  if ms == 180000 then timers[#timers + 1] = callback end
end
naive.cancel_timer = function(callback) cancelled[callback] = true end
naive.keymap.set("n", "Z", function()
  while #queue > 0 do table.remove(queue, 1)() end
end)
naive.keymap.set("n", "Q", recap.command)
naive.agent.providers[""] = function(question)
  questions[#questions + 1] = question
  return "  Ready.\n Check the release. "
end

local function focus(app, state)
  naive._route("workspace.focus", { attached = state ~= nil, focused = state == true })
  app:feed("Z")
end

local function turn(app, prompt)
  app:turn(prompt, "Done")
  app:feed("Z")
end

local function start(app)
  app:open("/work/demo")
  focus(app, true)
  turn(app, "Build")
  turn(app, "Check")
  t.eq(0, #timers)
  turn(app, "Release")
end

local function text(app, width)
  local node = recap.render { session = app:current(), owns_draft = true, height = 30, width = width or 100 }
  if not node then return end
  local lines = {}
  for _, line in ipairs(node.text) do
    if line[2] then lines[#lines + 1] = line[2].text end
  end
  return table.concat(lines, " ")
end

t.describe("Session recap", function()
  t.it("waits three minutes and shows the result once on return", function(app)
    start(app)
    focus(app, false)
    t.eq(0, #questions)
    t.eq(1, #timers)
    timers[1]()
    app:feed("Z")
    t.eq(1, #questions)
    t.eq(nil, text(app))
    local input = naive.json.decode(questions[1].text:match("[^\n]+$"))
    assert(input.chat:find("User: Build") and input.chat:find("User: Release"))
    focus(app, true)
    t.eq("Ready. Check the release.", text(app, 24))
    focus(app, false)
    focus(app, true)
    t.eq(1, #questions)
    t.eq(nil, text(app))
  end)

  t.it("waits for the last visible view to disappear even after the timer", function(app)
    start(app)
    timers[1]()
    app:feed("Z")
    t.eq(0, #questions)
    app:open("/work/other")
    app:panes(100, 24)
    app:feed("Z")
    t.eq(1, #questions)
    t.eq(nil, text(app))
  end)

  t.it("ignores detached clients and superseded timers", function(app)
    start(app)
    t.eq(nil, cancelled[timers[1]])
    turn(app, "Again")
    t.eq(true, cancelled[timers[1]])
    t.eq(nil, cancelled[timers[2]])
    focus(app, false)
    timers[1]()
    app:feed("Z")
    t.eq(0, #questions)
    focus(app, nil)
    timers[2]()
    app:feed("Z")
    t.eq(0, #questions)
    focus(app, true)
    t.eq(0, #questions)
    focus(app, false)
    t.eq(1, #questions)
  end)

  t.it("allows manual recaps with automatic recaps off and caps Unicode safely", function(app)
    naive.g.recap = false
    app:open("/work/demo")
    focus(app, true)
    turn(app, "One")
    naive.agent.providers[""] = function() return string.rep("ñ", 405) end
    app:feed("Q")
    app:feed("Z")
    t.eq(string.rep("ñ", 399) .. "…", text(app, 500))
    turn(app, "Two")
    turn(app, "Three")
    t.eq(nil, text(app))
    t.eq(0, #timers)
  end)

  t.it("never falls back to a different provider", function(app)
    naive.agent.providers[""] = nil
    naive.agent.defaults.agent = "other"
    local calls = 0
    naive.agent.providers.other = function() calls = calls + 1 end
    app:open("/work/demo")
    focus(app, true)
    for i = 1, 3 do turn(app, "Build " .. i) end
    app:feed("Q")
    app:feed("Z")
    t.eq(0, #timers)
    t.eq(0, calls)
  end)

  t.it("drops a late answer after another prompt", function(app)
    start(app)
    local done
    naive.agent.providers[""] = function()
      return naive.task.wait(function(finish) done = finish end)
    end
    app:feed("Q")
    app:feed("Z")
    assert(done)
    turn(app, "Changed plans")
    queue[#queue + 1] = function() done("Stale") end
    app:feed("Z")
    t.eq(nil, text(app))
  end)
end)

t.it("cancels automatic work on backend change and named policy replacement", function(app)
  start(app)
  naive._route("session.backend_changed", {session=app:current(), from="test"})
  app:feed("Z")
  assert(cancelled[timers[1]])
  turn(app, "Another")
  naive.scope("recap", { clear = true }):close()
  assert(cancelled[timers[2]])
  focus(app, false)
  timers[2]()
  app:feed("Z")
  t.eq(0, #questions)
end)

t.it("replaces an existing note even when the session observer is absent", function(app)
  start(app)
  naive.scope("session_state", { clear = true }):close()
  turn(app, "Replacement")
  t.eq(2, #timers)
  assert(cancelled[timers[1]] and not cancelled[timers[2]])
  focus(app, false)
  timers[1]()
  timers[2]()
  app:feed("Z")
  t.eq(1, #questions)
  focus(app, true)
  t.eq("Ready. Check the release.", text(app))
end)
