local app = naive.headless.new { width = 80, height = 12 }
app:open("/work/alpha")
app:submit("One")
app:notify("reply", { session = 1, text = "Done" })
app:lua([[
  opened, moves, home = {}, {}, "b"
  resource = naive.resources.create { title = "Jobs", render = function(win)
    return naive.ui.document { key = "body", buffer = win.primary }
  end }
  jobs = naive.buffers.get_or_create(resource, "jobs")
  local items = {}
  for i, id in ipairs { "a", "b", "c", "d" } do
    items[i] = { id = id, lines = { {
      id = "row", text = "Job " .. id,
      prefix = i < 3 and { { text = "▾ ", style = "muted" }, { text = "✓ ", style = "success" } } or { text = "- ", style = "muted" },
    } } }
  end
  jobs:replace(items)
  naive.keymap.set("n", "<CR>", function(ctx) opened[#opened + 1] = ctx.target.item end, { buffer = jobs, target = "item" })
  naive.ui.root(function() return naive.ui.row {
    naive.ui.document {
      key = "jobs", buffer = jobs, home = home, cursorline = "sidebar.selected",
      activate_on_click = true, focus_on_click = false,
      on_move = function(item) moves[#moves + 1] = item or "gone" end,
      decorate = function(pos)
        if pos.item == "c" then return { suffix = { text = " one", style = "muted" } } end
        return { suffix = { { text = " two", style = "muted" }, { text = " spans", style = "warning" } } }
      end,
    },
    naive.ui.document { key = "other", buffer = jobs, cursorline = true },
  } end)
]])

local function at(key)
  return (app:lua(("print(naive.ui.document_state(%q).cursor.item)"):format(key)):gsub("\n", ""))
end
local function focused()
  return (app:lua("local s = naive.ui.document_state; print(s('jobs').focused, s('other').focused)"):gsub("%s+", " "))
end
local function band(y, column)
  for x, row, _, _, bg in app:cells() do
    if x == (column or 30) and row == y then
      return bg
    end
  end
end
local function color(name)
  return app:lua(("=naive.ui.highlight.get(%q).bg"):format(name)):match("#%x+")
end
local function moved(expected)
  local got
  for _ = 1, 50 do
    app:wait(20)
    got = app:lua("print(table.concat(moves, ' '))"):gsub("\n", "")
    if #got >= #expected then
      break
    end
  end
  app:lua("moves = {}")
  assert(got == expected, ("expected %q, found %q"):format(expected, got))
end
app:lua("naive.colorscheme('naive', { overrides = { ['sidebar.selected'] = { bg = '#123456' } } })")
local selected, line = color("sidebar.selected"), color("cursorline")
assert(selected ~= line)

local screen = app:screen()
assert(screen:match("^▾ ✓ Job a two spans") and screen:find("- Job c one", 1, true), screen)
assert(at("jobs") == "b" and at("other") == "a")

app:feed("<C-h>")
assert(focused() == "true false", focused())
assert(band(1) == selected and band(0) ~= selected)
assert(band(0, 50) == band(1, 50), "the default cursorline needs the focus")
moved("b")
app:feed("j")
assert(at("jobs") == "c" and band(2) == selected)
moved("c")
app:feed("l")
app:lua("naive.ui.redraw()")
moved("")
app:feed("yy")
app:lua("assert(naive.registers.get().text == 'Job c')")
app:lua("jobs:patch { changed = { { id = 'a', lines = { { id = 'row', text = 'Job a again' } } } } }")
assert(at("jobs") == "c", "updates keep a focused reader in place")
app:lua("home = 'd'; naive.ui.redraw()")
assert(at("jobs") == "d", "a new home moves even a focused reader")
moved("d")
app:feed("gg")
moved("a")
app:feed("<C-l>")
moved("gone")
assert(focused() == "false true", focused())
assert(at("jobs") == "d", "losing the focus goes home")
assert(band(3) == band(2), "a named cursorline needs the focus")
assert(band(0, 50) == line and band(1, 50) ~= line, "true uses the default group")
app:feed("<C-h>")
assert(band(0, 50) == band(1, 50), "the default cursorline needs the focus")
moved("d")
app:feed("<C-l>")
moved("gone")

app:click(4, 1)
assert(app:lua("=table.concat(opened, ' ')") == '"b"' and focused() == "false true" and at("jobs") == "d")
app:lua("home = 'missing'; naive.ui.redraw()")
assert(at("jobs") == "d")

app:lua([[
  local quiet = naive.buffers.get_or_create(resource, "quiet")
  local items = {}
  for i, id in ipairs { "a", "b", "c", "d" } do items[i] = { id = id, lines = { { id = "row", text = "Row " .. id } } } end
  quiet:replace(items)
  naive.ui.root(function() return naive.ui.row {
    naive.ui.document { key = "jobs", buffer = quiet, home = "b", focus_on_click = false },
    naive.ui.document { key = "other", buffer = jobs },
  } end)
]])
app:feed("<C-l>")
app:click(2, 3)
assert(
  at("jobs") == "b" and focused() == "false true",
  "a click without an action leaves the focus alone: " .. at("jobs") .. " " .. focused()
)

app:lua([[
  view_home, hidden = "b", true
  naive.ui.root(function() return naive.ui.row {
    naive.ui.document {
      key = "late", buffer = jobs, home = view_home, filter = hidden and function(id) return id ~= "b" end or nil,
    },
    naive.ui.document { key = "other", buffer = jobs },
  } end)
]])
app:feed("<C-l>")
assert(at("late") == "a")
app:lua("hidden = false; naive.ui.redraw()")
assert(at("late") == "b", "home applies when its item appears: " .. at("late"))
app:feed("<C-h>gg")
app:lua("hidden = true; naive.ui.redraw()")
app:lua("hidden = false; naive.ui.redraw()")
assert(at("late") == "a", "a focused reader stays where it is: " .. at("late"))
app:feed("<C-l>")
assert(at("late") == "b")

app:lua([[
  moves, shown = {}, true
  naive.ui.root(function() return naive.ui.row {
    shown and naive.ui.document {
      key = "jobs", buffer = jobs, on_move = function(item) moves[#moves + 1] = item or "gone" end,
    } or naive.ui.text("Nothing"),
    naive.ui.document { key = "other", buffer = jobs },
  } end)
]])
app:feed("<C-l><C-h>G")
moved("d")
app:lua([[naive.defer(0, function()
  local start = os.clock()
  repeat until os.clock() - start > 0.05
  naive.ui.redraw()
end)]])
app:feed("k")
app:wait(20)
assert(app:lua("=moves[1]") == '"c"', "a frame does not postpone the callback")
app:feed("j")
moved("c d")
app:lua("assert(jobs:patch(jobs.revision, { removed = { 'd' } }))")
moved("c")
app:lua("shown = false; naive.ui.redraw()")
moved("gone")

local virtual = naive.headless.new { width = 64, height = 12 }
virtual:open("/work/project")
virtual:feed("<Esc>")
virtual:lua([[
  local ui = naive.ui
  local resource = naive.resources.create { title = "Results", render = function() end }
  results = naive.buffers.get_or_create(resource, "results")
  results:replace {
    { id = "a", lines = { { id = "title", text = "First" } },
      virt_lines = { below = { { ui.span("src/", "muted"), ui.span("parser.lua") }, { ui.span("Line 12") } } } },
    { id = "b", lines = { { id = "title", text = "Second" } },
      virt_lines = { above = { { ui.span("src/input.lua") }, { ui.span("Line 24") } } } },
  }
  naive.keymap.set("n", "<CR>", function(ctx) activated = ctx.target.item end, { buffer = results, target = "item" })
  ui.root(function()
    return ui.document { key = "results", buffer = results, cursorline = "sidebar.selected", activate_on_click = true }
  end)
]])
local screen = virtual:screen()
assert(screen:find("First[^\n]*\nsrc/parser.lua[^\n]*\nLine 12[^\n]*\nsrc/input.lua[^\n]*\nLine 24[^\n]*\nSecond"), screen)
for _, click in ipairs { { 2, "a" }, { 3, "b" }, { 1, "a" }, { 4, "b" } } do
  virtual:click(2, click[1])
  virtual:lua(("assert(activated == %q and naive.ui.document_state('results').cursor.item == activated)"):format(click[2]))
end
virtual:feed("kyy")
virtual:lua("assert(naive.registers.get().text == 'First')")
virtual:feed("jyy")
virtual:lua("assert(naive.registers.get().text == 'Second')")
virtual:feed("ggVGy")
virtual:lua("assert(naive.registers.get().text == 'First\\nSecond')")

do
  local readers = naive.headless.new { width = 52, height = 10 }
  readers:open("/work/alpha")
  readers:feed("<Esc>")
  readers:lua([[
    ui = naive.ui
    local stop = naive.buffers.after_setup(function(buf)
      if buf.key ~= "output" then return end
      buf:decorate("diagnostics", function(pos, width)
        if pos.item == "suite" then
          return {
            suffix = ui.span("!"),
            right = ui.span(pos.folded and " fold" or (" " .. tostring(width))),
          }
        end
      end, { priority = 10 })
      buf:decorate("status", function(pos)
        if pos.item == "suite" then return { suffix = ui.span(" +"), fill = ui.span("."), right = ui.span("low") } end
      end)
    end)
    local resource = naive.resources.create { title = "Build", render = function() end }
    results = naive.buffers.get_or_create(resource, "output")
    header = { id = "suite", marker = { open = ui.span("v "), closed = ui.span("> ") },
      lines = { { id = "title", text = "Build" } } }
    results:replace {
      header,
      { id = "check", parent = "suite", lines = { { id = "result", text = "Unit" } } },
      { id = "extra", lines = { { id = "result", text = "Lint" } } },
    }
    rev = results.revision
    ui.root(function()
      return ui.row {
        ui.row { width = 18, ui.document { key = "short", buffer = results } },
        ui.document { key = "wide", buffer = results },
      }
    end)
    stop_hook = stop
  ]])
  local function header_is(expected)
    local shown = readers:screen()
    assert(shown:match("^[^\n]+") == expected, shown)
  end
  header_is("v Build +!..low 18v Build +!..................low 34")
  readers:feed("<C-h>za")
  header_is("> Build +!low foldv Build +!..................low 34")
  readers:feed("yy")
  readers:lua([[
    assert(naive.registers.get().text == "Build" and results.revision == rev)
    results:decorate("diagnostics", nil)
  ]])
  header_is("> Build +......lowv Build +......................low")
  readers:lua([[
    broken_calls = 0
    results:decorate("status", function() return { right = ui.span("new") } end)
    results:decorate("build", function() return { right = ui.span("a ") } end)
    results:decorate("broken", function(row)
      if row.folded then
        broken_calls = broken_calls + 1
        error("broken provider")
      end
      return { suffix = ui.span("unexpected") }
    end)
  ]])
  readers:wait(30)
  header_is("> Build      a newv Build                      a new")
  readers:lua([[
    assert(broken_calls == 1, "expected one failure per frame, got " .. tostring(broken_calls))
    results:decorate("build", nil)
    results:decorate("broken", function(row)
      if row.folded then return { fill = ui.span("no") } end
      return { suffix = ui.span("unexpected") }
    end)
  ]])
  readers:wait(30)
  header_is("> Build        newv Build                        new")
  readers:lua([[
    results:decorate("broken", function() return { suffix = ui.span("!") } end)
    assert(results:patch(rev, { updated = {
      { id = "check", parent = "suite", lines = { { id = "result", text = "Changed" } } },
    } }))
  ]])
  header_is("> Build!       newv Build!                       new")
  readers:lua([[
    results:replace { { id = "other", lines = { { id = "name", text = "Other" } } } }
    results:decorate("status", nil)
    stop_hook()
  ]])
  assert(readers:screen():find("^Other! +Other!"), readers:screen())
end
