local t = require("test")
local conversation = require("naive.conversation")

naive.g.default_tab = "shell"

t.describe("Shell-first sessions", function()
  t.it("appends one agent after three shells and keeps their numbers", function(app)
    app:open("/work")
    t.eq("Shell", conversation.title(assert(app:current())))
    local shells = {}
    for i = 1, 3 do
      if i > 1 then app:feed("<prefix>c") end
      shells[i] = t.tab(app)
      t.eq(i, shells[i].number)
      assert(shells[i].terminal)
    end
    app:feed("gac")
    t.eq({ number = 4, name = "" }, t.tab(app))
    assert(not naive.tabs.shell_only(app:current().id))
    app:draft("keep this")
    app:feed("<prefix>L")
    t.eq(shells[3], t.tab(app))
    for i = 1, 3 do
      app:feed("<prefix>" .. i)
      t.eq(shells[i], t.tab(app))
      app:feed("gac")
      t.eq(4, t.tab(app).number)
    end
    app:feed("gt")
    t.eq(shells[1], t.tab(app))
    app:feed("gT")
    app:feed("<prefix>X")
    assert(naive.tabs.shell_only(app:current().id))
    t.eq(shells[1], t.tab(app))
    app:feed("gac")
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
    app:open("/other")
    app:open("/work")
    local first = t.tab(app)
    app:panes(100, 24)
    app:feed("<C-w>v")
    local right = t.tab(app)
    assert(right.terminal and right.terminal ~= first.terminal)
    t.eq(1, right.number)
    local panes = app:panes(100, 24)
    assert(panes[6].focused)
    app:open("/other")
    assert(t.tab(app).terminal ~= right.terminal)
    app:open("/work")
    t.eq(right, t.tab(app))
    t.eq("  Sessions  2", panes[1].spans[1].text)
    t.eq(panes, app:panes(100, 24))
  end)
end)

t.it("keeps the agent selected by a custom entry hook when opening a shell", function(app)
  local stop = naive.sessions.before_enter:add(function(event) event.start = true end)
  app:open("/work")
  app:draft("keep this")
  app:feed("<prefix>c")
  t.eq(2, t.tab(app).number)
  app:feed("<prefix>L")
  t.eq({ number = 1, name = "" }, t.tab(app))
  t.eq("keep this", app:current().preview)
  stop()
end)
