local t = require("test")

naive.keymap.set("n", "Q", function()
  naive.tabs.rename("lost")
  error("cancel action")
end)

t.it("discards a staged rename when the action fails", function(app)
  app:open("/work")
  app:terminal_tab()
  local ok, err = pcall(function() app:feed("Q") end)
  assert(not ok and tostring(err):find("cancel action"))
  t.eq("", t.tab(app).name)
end)

t.describe("Terminal tabs", function()
  t.it("wraps in both directions and switches back to the last numbered tab", function(app)
    app:open("/alpha")
    app:terminal_tab()
    local first = t.tab(app)
    app:terminal_tab()
    local second = t.tab(app)
    t.eq(3, second.number)
    assert(first.terminal and second.terminal and first.terminal ~= second.terminal)
    app:feed("gt")
    t.eq(1, t.tab(app).number)
    app:feed("gT")
    t.eq(second, t.tab(app))
    app:feed("<prefix>2")
    t.eq(first, t.tab(app))
    app:feed("<prefix>3")
    t.eq(second, t.tab(app))
    app:feed("<prefix>L")
    t.eq(first, t.tab(app))
  end)

  t.it("renames only the selected tab and restores automatic titles on empty input", function(app)
    app:terminal_tab()
    local original = t.tab(app)
    app:feed("<prefix>,")
    assert(app:dialog().title:find("Rename tab"))
    app:filter("server")
    app:feed("<CR>")
    t.eq(nil, app:dialog())
    t.eq({ number = 2, name = "server", terminal = original.terminal }, t.tab(app))
    app:feed("<prefix>,")
    app:filter("discard")
    app:feed("<Esc>")
    t.eq("server", t.tab(app).name)
    app:feed("<prefix>1")
    t.eq("", t.tab(app).name)
    app:feed("<prefix>L")
    app:feed("<prefix>,")
    app:feed("<CR>")
    t.eq(original, t.tab(app))
  end)

  t.it("passes the selected group to custom terminal layouts", function(app)
    local ui = require("naive.ui")
    ui.window_tab = function(ctx, group)
      t.eq("windows", group.kind)
      assert(group.resource == ctx.windows[group.key])
      return ui.column { ui.text({ "Shell" }, { height = 1 }), group }
    end
    app:open("/alpha")
    for _ = 1, 2 do
      app:terminal_tab()
      local panes = app:panes(100, 24)
      assert(panes[2].focused)
      t.eq(23, panes[2].bounds.height)
    end
  end)

  t.it("places tabs below the header and keeps the sidebar in place", function(app)
    require("naive.defaults").setup { header = require("naive.components.header") }
    app:open("/alpha")
    local original = app:panes(100, 24)
    app:terminal_tab()
    local shell = app:panes(100, 24)
    t.eq({ x = 31, y = 1, width = 69, height = 1 }, shell[6].bounds)
    app:feed("<prefix>1")
    local agent = app:panes(100, 24)
    t.eq(original[5].bounds, agent[5].bounds)
    t.eq(shell[6].bounds, agent[6].bounds)
    assert(agent[7].transcript)
    t.eq(2, agent[7].bounds.y)
    app:feed("<prefix>B")
    t.eq(original[6].bounds, app:panes(100, 24)[6].bounds)
  end)

  t.it("keeps the terminal focused when toggling the sessions sidebar", function(app)
    app:open("/alpha")
    app:terminal_tab()
    local panes = app:panes(100, 24)
    t.eq({ x = 0, y = 0, width = 27, height = 1 }, panes[1].bounds)
    t.eq({ x = 27, y = 0, width = 3, height = 1 }, panes[2].bounds)
    t.eq({ x = 0, y = 1, width = 30, height = 1 }, panes[3].bounds)
    t.eq({ x = 0, y = 2, width = 30, height = 21 }, panes[4].bounds)
    t.eq({ x = 31, y = 0, width = 69, height = 1 }, panes[5].bounds)
    t.eq({ x = 31, y = 1, width = 69, height = 22 }, panes[6].bounds)
    assert(panes[6].focused)
    app:feed("<prefix>b")
    local wide = app:panes(100, 24)
    assert(wide[2].focused)
    t.eq(100, wide[1].bounds.width)
    t.eq(100, wide[2].bounds.width)
    app:feed("<prefix>b")
    t.eq(panes, app:panes(100, 24))
  end)
end)

t.it("renders compact labels at the measured width and routes clicks by identity", function(app)
  app:open("/work")
  app:terminal_tab()
  local first = t.tab(app)
  app:terminal_tab()
  local last = t.tab(app)
  app:feed("<prefix>,")
  app:filter("東京開発")
  app:feed("<CR>")
  local bar = app:panes(61, 12)[5].spans
  assert(bar)
  t.eq({ text = " 3: 東京… ", style = "tabs.active", clickable = true }, bar[3])
  t.eq("tabs.inactive", bar[1].style)
  app:feed("<prefix>1")
  local wide = app:panes(100, 24)[5].spans
  assert(wide)
  t.eq("  1: Agent  ", wide[1].text)
  t.eq("  2: shell  ", wide[2].text)
  t.eq("  3: 東京開発  ", wide[3].text)
  app:exit_terminal(first.terminal)
  app:click_span("tabs", 3)
  t.eq(last.terminal, t.tab(app).terminal)
  t.eq(2, t.tab(app).number)
  assert(not app:panes(100, 7)[4].spans)
end)

t.it("lets a plugin show a keyed window from ordinary styled text", function(app)
  local ui = require("naive.ui")
  local key, visible
  local stop = naive.windows.open_group:add(function(event)
    key = event.key
    event.cancelled = true
  end)
  local root = ui.root()
  ui.root(function(ctx)
    if not key then return root(ctx) end
    local link = ui.span(visible and "Back" or "Shell", "special")
    link.on_click = function() visible = not visible end
    return ui.column {
      ui.text({ "Windows", { link } }, { key = "switcher", height = 2 }),
      ui.stack {
        active = visible and 2 or 1,
        root(ctx),
        ui.windows { key = key, resource = ctx.windows[key] },
      },
    }
  end)
  app:open("/work")
  app:terminal_tab()
  local panes = app:panes(100, 24)
  assert(panes[6].transcript and panes[1].spans)
  t.eq("Shell", panes[1].spans[2].text)
  app:click_span("switcher", 2)
  local shell = app:panes(100, 24)
  assert(shell[2].focused and shell[1].spans)
  t.eq("Back", shell[1].spans[2].text)
  app:click_span("switcher", 2)
  assert(app:panes(100, 24)[6].transcript)
  stop()
end)

t.it("uses a custom startup program as the first tab and appends manual shells", function(app)
  local stop = naive.sessions.before_enter:add(function(event) event.start = { "nvim", "." } end)
  app:open("/work")
  local editor = t.tab(app)
  assert(editor.terminal)
  t.eq(1, editor.number)
  app:feed("<prefix>c")
  t.eq(2, t.tab(app).number)
  app:feed("<prefix>L")
  t.eq(editor, t.tab(app))
  app:feed("gac")
  t.eq({ number = 3, name = "" }, t.tab(app))
  stop()
end)

t.it("composes plugin window and restart listeners without overwriting bundled handlers", function(app)
  local seen, payloads = {}, {}
  local stop_open = naive.windows.open_group:add(function(event)
    seen[#seen + 1] = event.key
  end)
  local stop_first = naive.restarted:on(function(data)
    payloads[#payloads + 1] = "first:" .. data
  end)
  local stop_second = naive.restarted:on(function(data)
    payloads[#payloads + 1] = "second:" .. data
  end)
  app:open("/work")
  app:terminal_tab()
  t.eq(1, #seen)
  t.eq(2, t.tab(app).number)
  naive.restarted:emit("demo")
  t.eq({ "first:demo", "second:demo" }, payloads)
  stop_open()
  stop_first()
  stop_second()
end)

t.it("keeps a single set of tab hooks when the provider reloads", function()
  local hooks = {
    naive.sessions.before_delete, naive.sessions.before_enter, naive.windows.before_split,
    naive.windows.open_group, naive.windows.close_group, naive.terminals.toggle,
  }
  local counts = {}
  for i, hook in ipairs(hooks) do counts[i] = #hook.listeners end
  for _ = 1, 2 do
    package.loaded["naive.tabpages"] = nil
    local tabs = require("naive.tabpages").tabs
    naive.ui.root(function() return naive.ui.text("Workspace") end, tabs.layout)
    naive.sessions.before_enter:run { id = 42 }
    assert(tabs.tree(42) and not naive.tabs.tree(42))
    for i, hook in ipairs(hooks) do t.eq(counts[i], #hook.listeners) end
  end
end)
