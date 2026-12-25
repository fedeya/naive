local t = require("test")
local recap = require("naive.recap")

-- Titles ask the same agent.
naive.g.titles = false

-- Listeners and deferred work run as separate actions. Each case decides when.
local queue, timers, act = {}, {}, {}
naive.defer = function(ms, callback)
  if ms == 0 then queue[#queue + 1] = callback else timers[#timers + 1] = { ms = ms, run = callback } end
end
naive.keymap.set("n", "Z", function()
  while #queue > 0 do table.remove(queue, 1)() end
end)
naive.keymap.set("n", "Q", function() act.run() end)
naive.keymap.set("n", "R", recap.toggle)

-- Synthetic turns come from a provider without a name.
local function answer(reply, questions)
  naive.agent.providers[""] = function(question)
    if questions then questions[#questions + 1] = question end
    return reply
  end
end

local standing = { language = "es", goal = "Mover las pestañas a Lua", state = "Los tests pasan", next = "Elegir el orden de foco" }

---The text of the recap rows, or nil while they are hidden.
---@param app TestApp
---@param width? integer
local function card(app, width)
  for _, pane in ipairs(app:panes(width or 100, 30)) do
    local text = ""
    for _, part in ipairs(pane.spans or {}) do text = text .. part.text end
    if text:find("Recap", 1, true) then return text end
  end
end

---Pretend the current session left the screen some time ago. The next action draws it again.
local function leave(app, seconds)
  recap.seen[app:current().id] = os.time() - seconds
  act.run = function() end
  app:feed("Q")
end

---Click a span of the recap, which lives inside the conversation window.
local function click(app, index)
  local key
  act.run = function()
    for _, win in ipairs(naive.windows.list()) do
      if win.resource.kind == "conversation" then key = ("@window:%d:recap"):format(win.id) end
    end
  end
  app:feed("Q")
  app:click_span(key, index)
end

t.describe("Session recap", function()
  t.it("shows where a session stands after time away and keeps the answer", function(app)
    local questions = {}
    answer(standing, questions)
    app:open("/work/demo")
    app:turn("Quiero mover las pestañas a Lua", "Listo, los tests pasan.\n¿Qué orden de foco preferís?")
    app:feed("Z")
    t.eq(nil, card(app))
    leave(app, 3600)
    assert(card(app):find("Recap", 1, true))
    app:feed("Z")
    local text = card(app)
    for _, part in ipairs({ "Goal  Mover las pestañas a Lua", "Now   Los tests pasan", "Next  Elegir el orden de foco" }) do
      assert(text:find(part, 1, true), text)
    end
    assert(not text:find("asking", 1, true), text)
    local question = questions[1]
    assert(question.schema:find('"language".*"goal".*"state".*"next"') and question.timeout == recap.timeout)
    local input = naive.json.decode(question.text:match("[^\n]+$"))
    t.eq("demo", input.project)
    assert(input.chat:find("User: Quiero mover las pestañas a Lua", 1, true), input.chat)
    assert(input.chat:find("Assistant: Listo, los tests pasan.", 1, true), input.chat)
    t.eq({ goal = standing.goal, state = standing.state, next = standing.next }, recap.get(app:current()))
    -- Coming back again reads the saved answer.
    app:feed("R")
    t.eq(nil, card(app))
    leave(app, 3600)
    assert(card(app):find("Goal  Mover", 1, true))
    app:feed("Z")
    t.eq(1, #questions)
  end)

  t.it("stays hidden until asked for when the session was just on screen", function(app)
    answer(standing)
    recap.away = nil
    app:open("/work/demo")
    app:turn("First prompt", "Done")
    app:feed("Z")
    leave(app, 86400)
    t.eq(nil, card(app))
    app:feed("R")
    app:feed("Z")
    assert(card(app):find("Now   Los tests pasan", 1, true))
    click(app, 4)
    t.eq(nil, card(app))
  end)

  t.it("drops the recap when the conversation moves on", function(app)
    local questions = {}
    answer(standing, questions)
    app:open("/work/demo")
    app:turn("First prompt", "Done")
    app:feed("Z")
    app:feed("R")
    app:feed("Z")
    assert(recap.get(app:current()))
    app:turn("Second prompt", "Done again")
    app:feed("Z")
    t.eq(nil, recap.get(app:current()))
    t.eq(nil, card(app))
    app:feed("R")
    app:feed("Z")
    t.eq(2, #questions)
    assert(naive.json.decode(questions[2].text:match("[^\n]+$")).chat:find("Second prompt", 1, true))
  end)

  t.it("never saves an answer that arrives after another prompt", function(app)
    local done
    naive.agent.providers[""] = function()
      return naive.task.wait(function(finish) done = finish end)
    end
    app:open("/work/demo")
    app:turn("First prompt", "Done")
    app:feed("Z")
    app:feed("R")
    app:feed("Z")
    -- The last exchange fills in while the agent answers.
    local text = card(app)
    assert(text:find("asking Agent…", 1, true) and text:find("You   First prompt", 1, true), text)
    assert(text:find("Agent Done", 1, true), text)
    app:turn("Second prompt", "Done again")
    app:feed("Z")
    act.run = function() done(standing) end
    app:feed("Q")
    t.eq(nil, recap.get(app:current()))
    t.eq(nil, card(app))
  end)

  t.it("shows the last exchange when no agent can answer, and why one failed", function(app)
    naive.agent.providers[""] = nil
    app:open("/work/demo")
    app:turn("Rename the tab\nwith more detail", "Renamed it.\nAnything else?")
    app:feed("Z")
    app:feed("R")
    app:feed("Z")
    local text = card(app)
    assert(text:find("You   Rename the tab", 1, true) and text:find("Agent Renamed it.", 1, true), text)
    assert(not text:find("with more detail", 1, true) and not text:find("asking", 1, true), text)
    t.eq(nil, recap.get(app:current()))

    naive.agent.providers[""] = function() return nil, "Not signed in" end
    app:feed("R")
    app:feed("R")
    app:feed("Z")
    text = card(app)
    assert(text:find("Not signed in", 1, true) and text:find("You   Rename the tab", 1, true), text)
    for _, invalid in ipairs({ { goal = "Only a goal" }, { goal = " ", state = "x" }, "text" }) do
      answer(invalid)
      app:feed("R")
      app:feed("R")
      app:feed("Z")
      assert(card(app):find(" gave no ", 1, true), card(app))
      t.eq(nil, recap.get(app:current()))
    end
  end)

  t.it("asks ahead of time once the conversation rests", function(app)
    local questions = {}
    answer(standing, questions)
    app:open("/work/demo")
    app:turn("First prompt", "Done")
    app:feed("Z")
    t.eq(1, #timers)
    t.eq(recap.rest * 1000, timers[1].ms)
    act.run = timers[1].run
    app:feed("Q")
    t.eq(1, #questions)
    assert(recap.get(app:current()))
    t.eq(nil, card(app))
    -- A recap that is already there needs no second question.
    app:feed("Q")
    t.eq(1, #questions)

    -- A prompt sent during the rest cancels the question.
    app:turn("Second prompt", "Done again")
    app:feed("Z")
    app:turn("Third prompt", "Done once more")
    app:feed("Z")
    t.eq(3, #timers)
    act.run = timers[2].run
    app:feed("Q")
    t.eq(1, #questions)

    -- Another session waits for a delegated turn, and nobody asked for the rest.
    local session = app:current()
    act.run = function() naive.emit("session.idle", { session = session, outcome = "completed", delegated = true }) end
    app:feed("Q")
    app:feed("Z")
    recap.rest = nil
    app:turn("Fourth prompt", "Done")
    app:feed("Z")
    t.eq(3, #timers)
  end)

  t.it("keeps each field to one stored line and two rows on screen", function(app)
    t.eq("a b", recap.clean("  a\n\tb "))
    t.eq(nil, recap.clean(" \n "))
    t.eq(nil, recap.clean(7))
    t.eq(string.rep("ñ", 240), recap.clean(string.rep("ñ", 300)))
    answer({ language = "en", goal = string.rep("word ", 60), state = "Short", next = "" })
    app:open("/work/demo")
    app:turn("First prompt", "Done")
    app:feed("Z")
    app:feed("R")
    app:feed("Z")
    t.eq(nil, recap.get(app:current()).next)
    local text = card(app, 60)
    assert(text:find("…", 1, true) and not text:find("Next", 1, true), text)
    local _, words = text:gsub("word", "")
    assert(words < 30, text)
  end)
end)
