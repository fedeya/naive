local t = require("test")
local titles = require("naive.titles")

-- Listeners run as separate actions. Each case decides when.
local queue, act = {}, {}
naive.defer = function(ms, callback)
  if ms == 0 then queue[#queue + 1] = callback end
end
naive.keymap.set("n", "Z", function()
  while #queue > 0 do table.remove(queue, 1)() end
end)
naive.keymap.set("n", "Q", function() act.run() end)

-- Synthetic turns come from a provider without a name.
local function answer(title, questions)
  naive.agent.providers[""] = function(question)
    if questions then questions[#questions + 1] = question end
    return { language = "es", title = title }
  end
end

t.describe("Session titles", function()
  t.it("asks the agent of the session once and saves its title", function(app)
    local questions = {}
    answer("  Títulos de sesión ", questions)
    app:open("/work/demo")
    app:turn("Arreglar los títulos\ncon más detalle", "Listo")
    t.eq("Arreglar los títulos", app:current().title)
    app:feed("Z")
    t.eq("Títulos de sesión", app:current().title)
    local question = questions[1]
    assert(question.schema:find('"language".*"title"') and question.timeout == titles.timeout)
    local input = naive.json.decode(question.text:match("[^\n]+$"))
    t.eq("demo", input.project)
    t.eq("Arreglar los títulos\ncon más detalle", input.first_message)
    app:turn("Otra pregunta", "Listo")
    app:feed("Z")
    t.eq(1, #questions)
    t.eq("Títulos de sesión", app:current().title)
  end)

  t.it("keeps the title from the prompt when the answer cannot be one", function(app)
    app:open("/work/demo")
    for i, title in ipairs({ "", "Two\nlines", string.rep("x", 81), "First prompt 4", 7 }) do
      if i > 1 then app:open("/work/demo" .. i) end
      answer(title)
      app:turn("First prompt " .. i, "Done")
      app:feed("Z")
      t.eq("First prompt " .. i, app:current().title)
    end
    t.eq(nil, titles.clean(" \t "))
    t.eq(string.rep("ñ", 80), titles.clean(string.rep("ñ", 80)))
  end)

  t.it("sends at most the first characters of a long prompt", function(app)
    local questions = {}
    answer("Short", questions)
    titles.prompt_chars = 5
    app:open("/work/demo")
    app:turn("añañañ and more", "Done")
    app:feed("Z")
    t.eq("añaña", naive.json.decode(questions[1].text:match("[^\n]+$")).first_message)
    t.eq("Short", app:current().title)
  end)

  t.it("never replaces a rename made while the agent was thinking", function(app)
    local done
    naive.agent.providers[""] = function()
      return naive.task.wait(function(finish) done = finish end)
    end
    app:open("/work/demo")
    app:turn("First prompt", "Done")
    app:feed("Z")
    local id = app:current().id
    act.run = function() naive.sessions.set_title(id, "  Mine ") end
    app:feed("Q")
    t.eq("Mine", app:current().title)
    act.run = function() done({ language = "en", title = "Too late" }) end
    app:feed("Q")
    t.eq("Mine", app:current().title)
    for _, invalid in ipairs({ "", "Two\nlines", string.rep("x", 81), 7 }) do
      act.run = function() assert(not pcall(naive.sessions.set_title, id, invalid)) end
      app:feed("Q")
    end
    t.eq("Mine", app:current().title)
  end)

  t.it("asks nobody when titles are off or the agent cannot answer", function(app)
    local questions = {}
    answer("Short", questions)
    naive.g.titles = false
    app:open("/work/demo")
    app:turn("First prompt", "Done")
    app:feed("Z")
    naive.g.titles = nil
    naive.agent.providers[""] = nil
    app:open("/work/other")
    app:turn("Second prompt", "Done")
    app:feed("Z")
    t.eq(0, #questions)
    t.eq("Second prompt", app:current().title)
  end)
end)
