local t = require("test")
local conversation = require("naive.conversation")

naive.g.default_tab = "shell"

t.describe("Shell-first sessions", function()
  t.it("appends one agent after three shells and keeps their numbers", function(app)
    app:open("/work")
    t.eq("Shell", conversation.title(assert(app:current())))
    local shells = {}
    for i = 1, 3 do
      if i > 1 then app:feed(" c") end
      shells[i] = t.tab(app)
      t.eq(i, shells[i].number)
      assert(shells[i].terminal)
    end
    app:feed(" ac")
    t.eq({ number = 4, name = "" }, t.tab(app))
    assert(not naive.tabs.shell_only(app:current().id))
    app:draft("keep this")
    app:feed(" l")
    t.eq(shells[3], t.tab(app))
    for i = 1, 3 do
      app:feed(" " .. i)
      t.eq(shells[i], t.tab(app))
      app:feed(" ac")
      t.eq(4, t.tab(app).number)
    end
    app:feed(" ]")
    t.eq(shells[1], t.tab(app))
    app:feed(" [")
    app:feed(" X")
    assert(naive.tabs.shell_only(app:current().id))
    t.eq(shells[1], t.tab(app))
    app:feed(" ac")
    t.eq("keep this", app:current().preview)
  end)

  t.it("returns to the prompt when the only shell exits", function(app)
    app:open("/work")
    local shell = t.tab(app)
    app:exit_terminal(assert(shell.terminal))
    t.eq({ number = 1, name = "" }, t.tab(app))
    for _, pane in ipairs(app:panes(100, 24)) do
      if pane.prompt then
        assert(pane.focused)
        return
      end
    end
    error("missing prompt")
  end)

  t.it("splits the first shell and restores its selected pane across sessions", function(app)
    app:open("/work")
    local first = t.tab(app)
    app:panes(100, 24)
    app:feed(" wv")
    local right = t.tab(app)
    assert(right.terminal and right.terminal ~= first.terminal)
    t.eq(1, right.number)
    local panes = app:panes(100, 24)
    assert(panes[3].focused)
    app:open("/other")
    assert(t.tab(app).terminal ~= right.terminal)
    app:open("/work")
    t.eq(right, t.tab(app))
    -- The status line now counts the shell of the other session.
    local function shape(list)
      local found = {}
      for i, pane in ipairs(list) do found[i] = { pane.bounds, pane.focused } end
      return found
    end
    t.eq(shape(panes), shape(app:panes(100, 24)))
  end)
end)

t.it("keeps the agent selected by a custom entry hook when opening a shell", function(app)
  naive.sessions.on_enter(function() return true end)
  app:open("/work")
  app:draft("keep this")
  app:feed(" c")
  t.eq(2, t.tab(app).number)
  app:feed(" l")
  t.eq({ number = 1, name = "" }, t.tab(app))
  t.eq("keep this", app:current().preview)
end)
