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

-- The navigator is a window in the active tab.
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
  assert(nav.uri == "sessions://all" and nav.companion and nav.group == naive.windows.list()[2].group)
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
assert(not width(), layout:screen())
layout:feed("<leader>c")
assert(layout:inspect().mode == "Terminal" and width() == 30, layout:screen())
layout:lua([[
  local w = naive.windows
  shell_nav = w.find { group = w.current().group, resource = nav.resource }
  assert(shell_nav.id ~= nav.id and shell_nav.visible and not w.visible(nav.id))
]])
layout:feed("<prefix>[")
layout:lua("assert(naive.windows.current().zoomed)")
assert(not width(), layout:screen())
layout:feed("<leader>wz")
assert(width() == 28, layout:screen())
layout:feed("<C-h><leader>wx")
layout:lua("assert(naive.windows.current().id == nav.id)")
for _, pane in ipairs(layout:inspect().windows) do
  if pane.title == "Sessions" then assert(pane.bounds[1] > 0) end
end
layout:feed("<leader>wc")
layout:lua("assert(not naive.windows.get(nav.id))")
assert(not width(), layout:screen())
layout:feed("<leader>b")
assert(width() == 30, layout:screen())
layout:resize(65, 24)
assert(not width(), layout:screen())
layout:resize(114, 24)
assert(width() == 30, layout:screen())

-- Opening a tab from the navigator enters the terminal. Hiding its
-- navigator leaves the previous tab's window intact.
layout:feed("<C-h>")
layout:lua("nav = naive.windows.current(); assert(nav.companion)")
layout:feed("<leader>c")
assert(layout:inspect().mode == "Terminal", layout:screen())
layout:feed("<prefix>b")
assert(not width(), layout:screen())
layout:feed("<prefix>[")
assert(width() == 30, layout:screen())

-- Replacing the navigator keeps the new window in its slot.
layout:lua([[
  local w = naive.windows
  local side = w.find { group = w.current().group, uri = "sessions://all" }
  w.open(naive.sessions.list()[1].conversation, { replace = side.id })
]])
assert(not width(), layout:screen())
layout:lua("assert(not naive.windows.current().companion)")
