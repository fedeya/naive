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
  return (app:lua([[
    local list = naive.ui.cursor().list
    return list:match('[^:]+$') .. ' ' .. naive.ui.document_state(list).cursor.item
  ]]):gsub('[\n"]', ""))
end

session("/work/alpha", "Fix the parser", "reply")
session("/work/alpha", "Run the tests")
session("/work/beta", "Write the docs", "approval")
app:lua("naive.sessions.focus(2)")

app:feed("<Esc>")
assert(shows("Write the docs") and shows("Fix the parser") and shows("▾ Working  1") and shows("Run the tests"), app:screen())

app:feed("]p")
assert(app:screen():match("^  ‹ beta  1") and shows("Write the docs") and not shows("Fix the parser"), app:screen())
assert(app:inspect().session == 2)
app:feed("[p")
assert(app:screen():match("^  ‹ alpha  2") and shows("Fix the parser") and shows("Run the tests") and not shows("Write the docs"), app:screen())

app:feed("<C-h>-")
assert(app:screen():match("^  Sessions  3") and shows("Write the docs") and shows("Fix the parser"), app:screen())
app:feed("gg.")
assert(app:screen():match("^  ‹ beta  1") and shows("Write the docs") and not shows("Fix the parser"), app:screen())
assert(app:inspect().session == 2)

app:feed("]s")
assert(app:inspect().session == 3 and app:screen():match("^  ‹ beta  1"), app:screen())

app:feed("<C-h>-")
assert(app:screen():match("^  Sessions  3"), app:screen())
app:feed("Gk<CR>")
assert(shows("▸ Working  1") and not shows("Run the tests"), app:screen())
app:feed("<CR>")
assert(shows("▾ Working  1") and shows("Run the tests"), app:screen())

app:lua("naive.sessions.set_stage(1, 'settled')")
local rows = {}
for row in app:screen():gmatch("[^\n]+") do rows[#rows + 1] = row end
assert(rows[#rows - 1]:find("▸ Settled  1", 1, true), app:screen())
assert(not shows("Fix the parser"), app:screen())
app:feed("<C-h>s")
assert(cursor() == "settled 1", cursor())
assert(app:screen():find("▾ Settled  1[^\n]*\n[^\n]*Fix the parser[^\n]*\n    alpha"), app:screen())
app:feed("s")
assert(cursor():match("^sessions "), cursor())
assert(shows("▸ Settled  1") and not shows("Fix the parser"), app:screen())

app:feed("p")
assert(app:screen():find("Filter sidebar", 1, true) and app:screen():find("beta", 1, true), app:screen())
app:feed("<CR>")
assert(app:screen():match("^  ‹ "), app:screen())
app:feed("s")
assert(cursor() == "settled 1", cursor())
assert(app:screen():find("Fix the parser[^\n]*\n    alpha"), app:screen())
app:feed("-")
assert(app:screen():match("^  Sessions  2"), app:screen())
app:feed("s")
assert(cursor():match("^sessions "), cursor())

for _, split in ipairs({ false, true }) do
  local reader = naive.headless.new({ width = 145, height = 18 })
  reader:open("/work/alpha")
  reader:submit("Review docs")
  reader:lua("naive.sessions.create({ cwd = '/work/alpha' })")
  reader:submit("Run tests")
  reader:lua("naive.sessions.create({ cwd = '/work/alpha' })")
  reader:submit("Update billing")
  reader:notify("reply", { session = 3, text = "Updated billing." })
  reader:feed("<Esc>")
  if split then
    reader:lua([[
      local resource = naive.resources.get_or_create { uri = "sessions://all", scope = "client" }
      naive.windows.open(resource, { split = "right" })
    ]])
  else
    reader:feed("<C-h>")
  end
  reader:notify("approval", { session = 2, text = "Run tests?" })
  local screen = reader:screen()
  assert(screen:find("Update billing[^\n]*\n    Project root[^\n]*\n[^\n]*Working  2[^\n]*\n[^\n]*! Run tests"), screen)
  if split then
    assert(screen:match("^[^\n]*\n " .. string.rep("─", 28) .. " │[^\n]*\n  ! Run tests"), screen)
  end
  reader:feed(split and "[s" or "]s")
  assert(reader:inspect().session == (split and 1 or 2), reader:screen())
  assert(reader:screen():find("Working  1", 1, true), reader:screen())
end

local family = naive.headless.new({ width = 100, height = 18 })
family:open("/work/alpha")
family:submit("Review docs")
family:lua("naive.sessions.create({ cwd = '/work/alpha' })")
family:submit("Fix parser")
family:lua([[
  naive.sessions.create({ parent = 2, background = true, prompt = "Test parser", title = "Test parser",
    links = { ["naive:subagent"] = "spawn" } })
]])
family:feed("<Esc><C-h>")
assert(not family:screen():find("Test parser", 1, true), family:screen())
family:notify("approval", { session = 3, text = "Run tests?" })
assert(family:screen():find("● Fix parser[^\n]*\n    Project root[^\n]*\n    ↳ ! Test parser[^\n]*\n        Project root[^\n]*\n  ● Review docs"), family:screen())
family:feed("]s")
assert(family:inspect().session == 3, family:screen())

local tabs = naive.headless.new({ width = 100, height = 24 })
tabs:open("/work/alpha")
tabs:feed("<Esc><prefix>c<prefix>[")
tabs:drag(30, 0, 40, 0)
assert(tabs:screen():match("^  Sessions [^\n]*│  1: Agent    2: shell"), tabs:screen())
tabs:click(56, 0)
assert(tabs:inspect().mode == "Terminal", tabs:screen())
tabs:resize(65, 24)
assert(tabs:screen():match("^  Sessions [^\n]*│  1: Agent    2: shell"), tabs:screen())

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
assert(layout:screen():find("\n " .. string.rep("─", 38) .. " │", 1, true), layout:screen())
layout:feed("<C-l><C-w>s")
assert(layout:screen():find("├", 1, true), layout:screen())
layout:drag(40, 4, 33, 4)
assert(width() == 33, layout:screen())
layout:feed("<prefix>wrh<Esc>")
assert(width() == 28, layout:screen())
layout:feed("<C-w>z")
assert(width() == 28, layout:screen())
layout:feed("<prefix>c")
assert(layout:inspect().mode == "Terminal" and width() == 28, layout:screen())
layout:feed("<prefix>[")
layout:lua("assert(naive.windows.current().zoomed)")
assert(width() == 28, layout:screen())
layout:feed("<C-w>z<C-h>")
assert(layout:inspect().focused == nav, layout:screen())

layout:feed("<prefix>c")
assert(layout:inspect().mode == "Terminal" and width() == 28, layout:screen())
layout:feed("<prefix>b")
assert(not width(), layout:screen())
layout:feed("<prefix>1")
assert(not width(), layout:screen())
layout:feed("<prefix>b")
assert(width() == 28, layout:screen())
layout:resize(65, 24)
assert(width() == 28, layout:screen())
layout:resize(30, 24)
assert(width() == 9, layout:screen())
layout:resize(114, 24)
assert(width() == 28, layout:screen())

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

local narrow = naive.headless.new({ width = 200, height = 24 })
narrow:open("/work/alpha")
narrow:feed("<Esc>")
narrow:lua([[
  naive.windows.open(naive.sessions.list({ active = true })[1].conversation, { split = "right" })
]])
local function check_split(width, transcripts)
  local windows = narrow:inspect().windows
  local count = 0
  for _, pane in ipairs(windows) do
    if pane.title == "Transcript" then count = count + 1 end
  end
  assert(windows[1].bounds[3] == width and count == transcripts, narrow:screen())
end
narrow:drag(30, 0, 140, 0)
check_split(140, 2)
narrow:drag(140, 0, 175, 0)
check_split(175, 1)
narrow:feed("<prefix>wrh<Esc>")
check_split(170, 2)
