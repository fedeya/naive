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

-- Resize the workspace without changing the selected tab or its splits.
local layout = naive.headless.new({ width = 114, height = 24 })
layout:open("/work/alpha")
local function width()
  for _, pane in ipairs(layout:inspect().windows) do
    if pane.title == "Sessions" then return pane.bounds[3] end
  end
end
layout:feed("<Esc><C-h>")
layout:lua([[
  nav = naive.windows.current()
  assert(nav.uri == "sessions://all" and nav.resizable)
]])
layout:feed(":resize<CR>l<Esc>")
assert(width() == 40, layout:screen())
layout:feed("<C-l><leader>ws")
assert(layout:screen():find("├", 1, true), layout:screen())
layout:drag(40, 4, 33, 4)
assert(width() == 33, layout:screen())
layout:feed("<prefix>wrh<Esc>")
assert(width() == 28, layout:screen())
layout:feed("<leader>wz<leader>c")
assert(layout:inspect().mode == "Terminal" and width() == 28, layout:screen())
layout:feed("<prefix>[")
layout:lua("assert(naive.windows.current().zoomed)")
layout:resize(65, 24)
layout:lua("assert(not naive.windows.visible(nav.id))")
layout:resize(114, 24)
layout:feed("<C-h><leader>wc")
assert(not width(), layout:screen())
layout:feed("<leader>b")
layout:lua("assert(naive.windows.visible(nav.id))")
assert(width() == 28)

-- Opening a tab from the persistent navigator still enters its terminal.
layout:feed("<C-h>")
layout:lua("assert(naive.windows.current().id == nav.id)")
layout:feed("<leader>c")
assert(layout:inspect().mode == "Terminal", layout:screen())
layout:feed("<prefix>b")
layout:lua("assert(not naive.windows.visible(nav.id)); naive.windows.focus(nav.id)")
layout:lua("assert(naive.windows.current().id == nav.id and naive.windows.visible(nav.id))")
