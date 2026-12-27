local app = naive.headless.new { width = 80, height = 12 }
app:open("/work/alpha")
app:submit("One")
app:notify("reply", { session = 1, text = "Done" })
app:lua([[
  opened, home = {}, "b"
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
      prefetch = function(item) asked = item end,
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
local function band(y)
  for x, row, _, _, bg in app:cells() do
    if x == 30 and row == y then
      return bg
    end
  end
end
local selected = app:lua("=naive.ui.highlight.get('sidebar.selected').bg"):match("#%x+")

local screen = app:screen()
assert(screen:match("^▾ ✓ Job a two spans") and screen:find("- Job c one", 1, true), screen)
assert(at("jobs") == "b" and at("other") == "a")

app:feed("<C-h>")
assert(focused() == "true false", focused())
assert(band(1) == selected and band(0) ~= selected)
assert(app:lua("=asked") == '"b"')
app:feed("j")
assert(at("jobs") == "c" and app:lua("=asked") == '"c"' and band(2) == selected)
app:feed("yy")
app:lua("assert(naive.registers.get().text == 'Job c')")
app:lua("jobs:patch { changed = { { id = 'a', lines = { { id = 'row', text = 'Job a again' } } } } }")
assert(at("jobs") == "c", "updates keep a focused reader in place")
app:lua("home = 'd'; naive.ui.redraw()")
assert(at("jobs") == "d", "a new home moves even a focused reader")
app:feed("gg<C-l>")
assert(focused() == "false true", focused())
assert(at("jobs") == "d", "losing the focus goes home")
assert(band(3) ~= selected, "a named cursorline needs the focus")
app:lua("asked = nil; naive.ui.redraw()")
assert(app:lua("=asked") == "nil", "only the focused reader asks to preload")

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
