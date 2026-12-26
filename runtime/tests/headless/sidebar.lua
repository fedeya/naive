-- The sidebar across projects, with real keys. Replies are simulated.
local app = naive.headless.new({ width = 100, height = 24, projects = { "/work/alpha", "/work/beta" } })
local count = 0
local function session(path, prompt, result)
  if count == 0 then app:open(path) else app:lua(("naive.sessions.create({ cwd = %q })"):format(path)) end
  count = count + 1
  app:submit(prompt)
  if result then app:notify(result, { session = count, text = "Run cargo test?" }) end
end
local function shows(text) return app:screen():find(text, 1, true) ~= nil end
local function cursor()
  return (app:lua("local at = naive.ui.cursor() return at.list:match('[^:]+$') .. ' ' .. tostring(at.id)"):gsub('[\n"]', ""))
end

session("/work/alpha", "Fix the parser", "reply")
session("/work/alpha", "Run the tests")
session("/work/beta", "Write the docs", "approval")
app:lua("naive.sessions.focus(2)")

-- The project of the session is open. The other one says what it has going on.
app:feed("<Esc>")
assert(shows("▾ alpha  2") and shows("▾ Working  1") and shows("▾ Idle  1"), app:screen())
assert(app:screen():find("▸ beta  1 +! 1") and not shows("Write the docs"), app:screen())

-- Look at another project and stay in the session.
app:feed("]p")
assert(shows("▾ beta  1") and shows("▾ Needs you  1") and shows("Write the docs"), app:screen())
assert(app:screen():find("▸ alpha  2 +● 1") and shows("Run the tests") and not shows("Fix the parser"), app:screen())
assert(app:inspect().session == 2)
app:feed("[p")
assert(shows("▾ alpha  2") and shows("▸ beta  1"), app:screen())

-- Step into the project under the cursor. The others share one row.
app:feed("<C-h>.")
assert(app:screen():match("^ +alpha  2") and not shows("▾ alpha") and not shows("beta"), app:screen())
assert(app:screen():find("‹ Projects  1 +! 1"), app:screen())
assert(cursor() == "sessions 2", cursor())
app:feed("]p")
assert(app:screen():match("^ +beta  1") and shows("Write the docs") and shows("Run the tests"), app:screen())
assert(app:screen():find("‹ Projects  1 +● 1"), app:screen())
assert(app:inspect().session == 2)

-- Step back out to the project that was on view. Enter folds it.
app:feed("-")
assert(shows("▾ beta  1") and shows("▸ alpha  2"), app:screen())
assert(cursor() == "sessions project:/work/beta", cursor())
app:feed("<CR>")
assert(shows("▸ beta  1") and not shows("Write the docs"), app:screen())

-- Moving to a session of another project brings the view along.
app:feed("<CR>]s")
assert(app:inspect().session == 3 and shows("▾ beta  1") and shows("▸ alpha  2"), app:screen())

-- What is settled waits at the bottom, in a list of its own.
app:lua("naive.sessions.set_stage(1, 'settled')")
local rows = {}
for row in app:screen():gmatch("[^\n]+") do rows[#rows + 1] = row end
assert(rows[#rows - 1]:find("▸ Settled  1", 1, true), app:screen())
assert(shows("▸ alpha  1") and not shows("Fix the parser"), app:screen())
app:feed("<C-h><C-j>")
assert(cursor() == "settled section", cursor())
app:feed("<CR>")
assert(app:screen():find("▾ Settled  1[^\n]*\n[^\n]*Fix the parser +alpha"), app:screen())

-- The tab bar follows the divider, including its click targets.
local tabs = naive.headless.new({ width = 100, height = 24 })
tabs:open("/work/alpha")
tabs:feed("<Esc><leader>c<prefix>[")
tabs:drag(30, 0, 40, 0)
assert(tabs:screen():match("^  Sessions [^\n]*│  1: Agent   2: shell"), tabs:screen())
tabs:click(56, 0)
assert(tabs:inspect().mode == "Terminal", tabs:screen())
tabs:resize(65, 24)
assert(tabs:screen():match("^  1: Agent   2: shell"), tabs:screen())

-- A single navigator stays outside all tab trees.
local layout = naive.headless.new({ width = 114, height = 24 })
layout:open("/work/alpha")
local function width()
  for _, pane in ipairs(layout:inspect().windows) do
    if pane.title == "Sessions" then return pane.bounds[3] end
  end
end
layout:feed("<Esc><C-h>")
local nav = layout:inspect().focused
layout:lua([[
  assert(naive.ui.cursor().list == "sessions")
  assert(not naive.windows.current() and #naive.windows.list() == 1)
]])
layout:feed(":resize<CR>l<Esc>")
assert(width() == 40, layout:screen())
layout:feed("<C-l><leader>ws")
assert(layout:screen():find("├", 1, true), layout:screen())
layout:drag(40, 4, 33, 4)
assert(width() == 33, layout:screen())
layout:feed("<prefix>wrh<Esc>")
assert(width() == 28, layout:screen())
layout:feed("<leader>wz")
assert(width() == 28, layout:screen())
layout:feed("<leader>c")
assert(layout:inspect().mode == "Terminal" and width() == 28, layout:screen())
layout:feed("<prefix>[")
layout:lua("assert(naive.windows.current().zoomed)")
assert(width() == 28, layout:screen())
layout:feed("<leader>wz<C-h>")
assert(layout:inspect().focused == nav, layout:screen())

-- Changing tabs with the sidebar focused must still enter the new shell.
layout:feed("<leader>c")
assert(layout:inspect().mode == "Terminal" and width() == 28, layout:screen())
layout:feed("<prefix>b")
assert(not width(), layout:screen())
layout:feed("<prefix>1")
assert(not width(), layout:screen())
layout:feed("<prefix>b")
assert(width() == 28, layout:screen())
layout:resize(65, 24)
assert(not width(), layout:screen())
layout:resize(114, 24)
assert(width() == 28, layout:screen())

-- An explicit view of the same lists is an ordinary, independently closable split.
layout:lua([[
  local r = naive.resources.get_or_create { uri = "sessions://all", scope = "client" }
  naive.windows.open(r, { split = "right" })
]])
layout:lua([[
  local win = naive.windows.current()
  assert(win.uri == "sessions://all" and naive.ui.cursor().list == win.state.sessions)
  naive.windows.close()
]])
assert(width() == 28, layout:screen())

-- Different sessions share the same width and toggle. Another client starts fresh.
layout:lua("naive.sessions.create({ cwd = '/work/beta' })")
assert(layout:inspect().session == 2 and width() == 28, layout:screen())
layout:feed("<prefix>b")
layout:lua("naive.sessions.focus(1)")
assert(layout:inspect().session == 1 and not width(), layout:screen())
layout:feed("<prefix>b")
assert(width() == 28, layout:screen())
local other = naive.headless.new({ width = 114, height = 24 })
other:open("/work/alpha")
assert(other:inspect().windows[1].title == "Sessions" and other:inspect().windows[1].bounds[3] == 30)

-- A collapsed inner split must leave resize keys to the visible divider.
local narrow = naive.headless.new({ width = 200, height = 24 })
narrow:open("/work/alpha")
narrow:feed("<Esc>")
narrow:lua([[
  naive.windows.open(naive.sessions.list()[1].conversation, { split = "right", collapse_below = 80 })
]])
narrow:drag(30, 0, 140, 0)
assert(narrow:inspect().windows[1].bounds[3] == 140, narrow:screen())
narrow:feed("<prefix>wrh<Esc>")
assert(narrow:inspect().windows[1].bounds[3] == 135, narrow:screen())
