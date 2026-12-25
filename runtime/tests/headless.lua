-- Run through the CLI so these checks exercise the real TUI and backend bridge.
local function eventually(app, ready)
  for _ = 1, 20 do
    app:wait(10)
    if ready() then return end
  end
  error(app:screen())
end

local a = naive.headless.new()
local b = naive.headless.new({ width = 64, height = 16 })
for _, app in ipairs({ a, b }) do
  app:open("/work/project")
  app:submit("hello")
end
a:notify("reply", { session = 1, text = "only A" })
b:notify("reply", { session = 1, text = "only B" })
assert(a:screen():find("only A") and not a:screen():find("only B"))
assert(b:screen():find("only B") and not b:screen():find("only A"))

local cells = b:cells()
b:resize(48, 12)
assert(b:inspect().size[1] == 48)
local count, styled = 0, false
for x, y, symbol, fg, bg in cells do
  assert(x == count % 64 and y == count // 64)
  assert(type(symbol) == "string")
  if fg or bg then styled = true end
  count = count + 1
end
assert(count == 64 * 16 and styled)

-- Live changes repaint existing rows and stay local to this client.
do
  local function has_background(app, color)
    for _, _, _, _, bg in app:cells() do
      if bg == color then return true end
    end
    return false
  end
  a:feed("<Esc>:colorscheme paper<CR>")
  assert(has_background(a, "#ffffff") and not has_background(b, "#ffffff"))
  a:lua([[naive.colorscheme("naive", { overrides = { ["sidebar.current"] = { bg = "#123456" } } })]])
  assert(has_background(a, "#123456"))
  a:feed(":colorscheme<CR>paper<C-c>")
  assert(has_background(a, "#123456"))
  a:feed(":colorscheme naive<CR>")
  assert(not has_background(a, "#123456"))
end

-- Actions run inside the chosen UI state and go through normal dispatch.
assert(a:lua("probe = 12; print('hi'); return naive.projects.current()") == 'hi\n"/work/project"')
assert(a:lua("=probe") == "12" and b:lua("=probe") == "nil")
local before = #a:inspect().windows
a:lua("naive.windows.split('right')")
assert(#a:inspect().windows == before + 1)
a:lua("naive.projects.open('/work/other')")
assert(a:lua("=naive.projects.current()") == '"/work/other"')

-- Only the heading button opens the new-session picker.
local sidebar = naive.headless.new()
sidebar:open("/work/first")
local original = sidebar:inspect()
sidebar:input({ Mouse = { kind = { Down = "Right" }, column = 5, row = 1, modifiers = "" } })
local after = sidebar:inspect()
assert(after.dialog == original.dialog and after.focused == original.focused)
sidebar:click(28, 0)
assert(sidebar:screen():find("Choose project"))

-- Four two-line sessions fit below the header row. Only Enter changes sessions.
local sessions = naive.headless.new({ width = 80, height = 11 })
for i = 1, 9 do
  sessions:open("/work/project-" .. i)
  sessions:submit("Task " .. i)
  sessions:notify("reply", { session = i, text = "Done" })
end
sessions:feed("<Esc><C-h>")
for _, step in ipairs {
  { "G", 1 }, { "gg", 9 }, { "<C-d>", 7 }, { "<C-f>", 3 }, { "<C-u>", 5 },
  { "<C-b>", 9 }, { "j", 8 }, { "k", 9 }, { "G", 1 },
} do
  sessions:feed(step[1])
  assert(sessions:lua("=naive.ui.cursor().id") == tostring(step[2]), step[1] .. "\n" .. sessions:screen())
  assert(sessions:inspect().session == 9)
end
sessions:feed("<CR>")
assert(sessions:inspect().session == 1)

local ui = naive.headless.new()
ui:open("/work/example")
assert(ui:screen():find("Sessions"))
ui:feed("<Esc>:lua naive.g.hide_sidebar = true<CR>")
assert(not ui:screen():find("Sessions"))
ui:feed(":lua print('split'); naive.windows.split('right')<CR>")
eventually(ui, function() return ui:screen():find("• split", 1, true) end)
assert(not ui:screen():find("Transcript ·", 1, true), ui:screen())
ui:feed("<leader>wz")
assert(ui:screen():find("zoom") and not ui:screen():find("live"), ui:screen())

-- A reply below the viewport stays flagged until the reader returns to live output.
local history = naive.headless.new({ width = 132, height = 16 })
history:open("/work/history")
history:submit("Review the changes")
history:notify("reply", { session = 1, text = ("Earlier line\n"):rep(26) })
history:submit("Run the tests")
history:lua("naive.windows.split('right')")
local focused = history:inspect().focused
history:scroll(45, 5, "up")
history:scroll(45, 5, "up")
assert(history:screen():find("reading"), history:screen())
assert(not history:screen():find("New messages"))
history:notify("reply", { session = 1, text = "All tests passed" })
assert(select(2, history:screen():gsub("New messages", "")) == 1)
assert(select(2, history:screen():gsub("All tests passed", "")) == 1)
history:feed("<Esc>:colorscheme paper<CR>")
assert(history:screen():find("New messages"))
local previous, padding, outside
for x, y, symbol, fg, bg in history:cells() do
  if symbol == "↓" then
    assert(bg and bg ~= fg and previous == bg and padding == bg and outside ~= bg)
    history:click(x - 2, y)
    break
  end
  outside, padding, previous = padding, previous, bg
end
assert(history:inspect().focused == focused)
assert(not history:screen():find("reading"), history:screen())
assert(select(2, history:screen():gsub("All tests passed", "")) == 2)
assert(not history:screen():find("New messages"))
history:scroll(45, 5, "up")
assert(not history:screen():find("New messages"))

-- Interrupt from the composer without losing the draft or touching another session.
local stop = naive.headless.new()
stop:open("/work/background")
stop:submit("Keep working")
stop:open("/work/current")
for _, keys in ipairs({ "<prefix>x", "<Esc><leader>x", "<Esc>:interrupt<CR>" }) do
  stop:submit("Check this")
  stop:feed("<Esc>idraft")
  assert(stop:screen():find("Ctrl-a x interrupt", 1, true), stop:screen())
  stop:feed(keys)
  if keys == "<prefix>x" then assert(stop:inspect().mode == "Insert") end
  stop:lua([[
    assert(naive.sessions.turns(1)[1].status == "working")
    assert(naive.sessions.turns(2, { last = 1 })[1].status == "interrupted")
    assert(naive.sessions.draft(2) == "draft")
  ]])
end
stop:feed(":interrupt<CR>")
assert(stop:screen():find("No interruptible turn in the current session", 1, true))

-- Wait for a synthetic checkout with a submitted prompt and a separate draft.
local pending = naive.headless.new({ width = 60, height = 14 })
pending:lua([[
  require("naive.checkouts").create = function(_, done, report)
    finish_checkout = done
    report("Creating worktree naive/test")
  end
  naive.sessions.create({ cwd = "/work/project", prepare = true })
]])
pending:type("First prompt")
pending:feed("<CR>")
local screen = pending:screen()
assert(screen:find("› First prompt") and screen:find("Write a message…"), screen)
assert(screen:find("Creating worktree naive/test · %ds") and not screen:find("interrupt"), screen)
pending:type("Next draft")
pending:feed("<CR>")
pending:lua([[
  local turns = naive.sessions.turns(1)
  assert(#turns == 1 and turns[1].status == "queued" and turns[1].prompt == "First prompt")
  finish_checkout({ cwd = "/work/tree" })
]])
screen = pending:screen()
assert(screen:find("Next draft") and not screen:find("Creating worktree"), screen)
pending:lua([[
  local turns = naive.sessions.turns(1)
  assert(#turns == 1 and turns[1].status == "working" and turns[1].prompt == "First prompt")
]])
pending:notify("reply", { session = 1, text = "First reply" })
screen = pending:screen()
assert(screen:find("First reply") and screen:find("Next draft"), screen)

-- Click the actual cells of a rendered reply, including the continuation of a
-- long URL. Capture process arguments instead of launching desktop apps.
local links = naive.headless.new({ width = 80, height = 20 })
links:open("/work/links")
links:lua([[
  naive.system = function(argv)
    if argv[1] == "uname" then return { code = 0, stdout = "Darwin\n" } end
    assert(argv[1] == "open" and #argv == 2)
    opened = argv[2]
    return { code = 0 }
  end
]])
links:submit("Try these")
local url = "https://example.org/" .. string.rep("abc", 22) .. "Z"
links:notify("reply", { session = 1, text = "- 文 [Guide](docs/start.md#L4) and `src/File.rs:3`\n- " .. url .. ".\n- [Web](https://example.org/Q)" })
local function click_glyph(symbol, expected, offset)
  for x, y, glyph in links:cells() do
    if glyph == symbol then
      links:lua("opened = nil")
      links:click(x + (offset or 0), y)
      assert(links:lua("=opened") == expected, links:screen())
      return
    end
  end
  error(links:screen())
end
click_glyph("G", '"/work/links/docs/start.md"')
click_glyph("G", "nil", -1)
click_glyph("F", '"/work/links/src/File.rs"')
click_glyph("Z", '"' .. url .. '"')
click_glyph("Z", "nil", 1)
click_glyph("W", '"https://example.org/Q"')
click_glyph("Q", '"https://example.org/Q"')
click_glyph("Q", "nil", 1)
links:resize(110, 24)
click_glyph("Z", '"' .. url .. '"')

-- Changing agents keeps the current chat and sends context only on submit.
local chat = naive.headless.new()
chat:open("/work/project")
chat:submit("Review the parser")
chat:feed("<Esc><leader>ag")
assert(chat:screen():find("Wait for the current turn"))
chat:notify("reply", { session = 1, text = "Check unicode 🍊" })
chat:lua([[
  calls, submissions, switches = 0, 0, {}
  naive.on("session.backend_changed", function(event)
    switches[#switches + 1] = event.from .. "/" .. event.session.provider
  end)
  naive.on("session.before_submit", function(event)
    submissions = submissions + 1
    if event.context then
      calls = calls + 1
      captured = event.context
    end
  end)
]])
chat:feed("<leader>agclaude<CR>")
assert(chat:screen():find("Codex → Claude"), chat:screen())
chat:feed("<leader>agcodex<CR>")
eventually(chat, function()
  return chat:lua("=table.concat(switches, ',')") == '"codex/claude,claude/codex"'
end)
assert(chat:lua("=submissions") == "0")
chat:submit("One more check")
chat:notify("reply", { session = 1, text = "Parser is ready" })
chat:feed("<Esc><leader>agclaude<CR>")
assert(chat:lua("=calls") == "0")
chat:submit("Continue")
assert(chat:lua("=calls") == "1")
assert(chat:lua("=captured"):find("Check unicode 🍊"))
assert(chat:lua("=captured"):find("Parser is ready"))
assert(chat:screen():find("Review the parser") and chat:screen():find("Continue"))
chat:notify("reply", { session = 1, text = "Added parser checks" })
chat:feed("<Esc><leader>agcodex<CR>")
assert(chat:screen():find("Claude → Codex · resume"), chat:screen())
assert(chat:lua("=calls") == "1")
chat:submit("Review those tests")
assert(chat:lua("=calls") == "2")
local delta = chat:lua("=captured")
assert(delta:find("Added parser checks") and not delta:find("Parser is ready"), delta)
chat:notify("reply", { session = 1, text = "All green" })
chat:submit("One more thing")
assert(chat:lua("=calls") == "2")

-- A plugin can veto a switch and replace context, thread selection and labels.
chat:notify("reply", { session = 1, text = "Done" })
chat:lua([[
  naive.group("handoff"):clear()
  naive.on("session.before_backend_change", function(event)
    event.cancelled = true
  end, { once = true })
  naive.on("session.before_submit", function(event)
    assert(not event.context and not event.resume)
    replacement = event.session.provider
    event.context = "Custom project notes"
  end)
]])
chat:feed("<Esc><leader>agclaude<CR>")
assert(not chat:screen():find("Codex → Claude"))
chat:feed("<leader>agclaude<CR>")
assert(chat:screen():find("Codex → Claude") and not chat:screen():find("· resume"))
assert(chat:lua("=replacement") == "nil")
chat:submit("With my own plugin")
assert(chat:lua("=replacement") == '"claude"')
assert(chat:lua("=calls") == "2")

-- Listen to a background agent without playing audio on the test machine.
local sounds = naive.headless.new()
sounds:lua([[
  naive.g.github = false
  naive.g.statusline_git = false
  require("naive.paths").data = function() return "/dev/null" end
  played = {}
  naive.system = function(argv, opts, on_exit)
    assert(opts.timeout and on_exit)
    played[#played + 1] = argv[#argv]
  end
]])
sounds:open("/work/agent")
sounds:submit("review")
sounds:open("/work/other")
sounds:notify("approval", { session = 1, text = "Run tests?" })
sounds:wait(20)
assert(sounds:lua("=#played") == "1")
sounds:notify("reply", { session = 1, text = "Done" })
sounds:wait(20)
assert(sounds:lua("=#played == 2 and played[1] ~= played[2]") == "true")
assert(sounds:screen():find("Agent finished · review", 1, true), sounds:screen())
sounds:submit("fail")
sounds:notify("error", { session = 2, text = "Failed" })
sounds:wait(20)
assert(sounds:lua("=#played") == "2")
sounds:feed("<Esc>:sounds<CR>")
assert(sounds:screen():find("Agent sounds off"))
sounds:submit("silent")
sounds:notify("approval", { session = 2, text = "Run tests?" })
sounds:notify("reply", { session = 2, text = "Done" })
sounds:wait(20)
assert(sounds:lua("=#played") == "2")

-- Creation runs once per local session. Switching back only emits entry.
local lifecycle = naive.headless.new()
lifecycle:lua([[
  seen = {}
  local group = naive.group("navigation", { clear = true })
  group:on("session.create", function(event)
    table.insert(seen, "new " .. event.session.project)
  end)
  group:on("session.enter", function(event)
    table.insert(seen, "enter " .. event.session.id)
  end)
]])
lifecycle:open("/work/alpha")
lifecycle:lua('naive.projects.open("/work/beta")')
lifecycle:lua('naive.sessions.focus(1)')
lifecycle:wait(40)
assert(lifecycle:lua('=table.concat(seen, ",")') == '"new alpha,enter 1,new beta,enter 2,enter 1"')

-- A quick return before deferred listeners run must never delete the active session.
assert(lifecycle:lua("=#naive.sessions.list()") == "1")
assert(lifecycle:inspect().session == 1)

-- Check the first departure with the real navigation bindings and event queue.
local empty = naive.headless.new()
empty:open("/work/project")
empty:submit("keep this conversation")
empty:notify("reply", { session = 1, text = "Done" })
empty:feed("<Esc><leader>n<CR>")
assert(empty:inspect().session == 2)
empty:feed("<Esc>]s")
eventually(empty, function() return empty:lua("=#naive.sessions.list()") == "1" end)
assert(empty:inspect().session == 1)

local function leave_new(options, action)
  local app = naive.headless.new()
  app:open("/work/first")
  app:feed("<Esc>idraft")
  app:lua("naive.sessions.create(" .. options .. ")")
  app:wait(20)
  assert(app:lua("=#naive.sessions.list()") == "2")
  if action then app:lua(action) end
  app:lua("naive.sessions.focus(1)")
  app:wait(40)
  assert(app:inspect().session == 1)
  assert(app:lua('=naive.sessions.draft(1)') == '"draft"')
  return app:lua("=#naive.sessions.list()")
end

local project = '{ cwd = "/work/project" }'
assert(leave_new('{ cwd = "/work/project", prepare = true }') == "1")
assert(leave_new('{ cwd = "/work/tree", project = "/work/project" }') == "2")
assert(leave_new(project, 'naive.terminals.open({ split = "right", fresh = true })') == "2")
assert(leave_new(project, 'naive.sessions.set_draft(2, "keep")') == "2")
assert(leave_new(project, 'naive.sessions.create({ parent = 2 })') == "3")
assert(leave_new(project, 'naive.tabs.rename("review")') == "2")
assert(leave_new(project, 'naive.sessions.set_stage(2, "review")') == "2")
assert(leave_new(project, 'naive.group("empty_sessions"):clear()') == "2")

-- A one-column PNG with a red pixel above a blue one.
local images = naive.headless.new({ width = 100, height = 30 })
images:open("/work/example")
images:submit("Review this image")
images:notify("image", {
  session = 1, name = "sample.png",
  base64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAIAAAAW4yFwAAAADUlEQVR4nGP4zwAC/wEIAAH/2ZC7NQAAAABJRU5ErkJggg==",
})
local left, top, red, blue
for x, y, symbol, fg, bg in images:cells() do
  if symbol == "▀" then
    left, top = left or x, top or y
    red = red or fg == "#ff0000"
    blue = blue or bg == "#0000ff"
  end
end
assert(red and blue and images:screen():find("1×2"))
local function thumbnail_visible()
  local screen = images:screen()
  return screen:find(string.rep("▀", 10)) and not screen:find(string.rep("▀", 11))
end
assert(thumbnail_visible())
images:notify("reply", { session = 1, text = "Done" })
assert(images:screen():find("sample.png") and not images:screen():find("▀"), images:screen())
images:click(left, top - 1)
assert(thumbnail_visible(), images:screen())
images:resize(36, 20)
assert(images:screen():find("▀"))

-- The thumbnail opens a full-window dialog. The header still toggles output.
images:resize(100, 30)
local before = images:screen()
images:click(left, top)
assert(images:screen():find("Esc close") and images:screen():find(string.rep("▀", 28)), images:screen())
images:resize(60, 18)
assert(images:screen():find(string.rep("▀", 16)))
images:feed("<Esc>")
images:resize(100, 30)
assert(images:screen() == before, images:screen())
images:feed(":images<CR>")
assert(images:screen():find("Esc close"), images:screen())
images:feed("q")
assert(images:screen() == before)

images:click(left, top - 1)
assert(not images:screen():find("▀"))

-- The prompt and approval belong to the chat, including while the shell has focus.
local function pane(app, title)
  local match
  for _, window in ipairs(app:inspect().windows) do
    if window.title == title then
      assert(not match, "Duplicate " .. title)
      match = window
    end
  end
  return match
end

local questions = naive.headless.new({ width = 96, height = 21 })
questions:open("/work/chat")
questions:submit("Add an export")
questions:lua('naive.sessions.set_draft(1, "keep my draft")')
questions:lua([[
  local respond = naive.requests.respond
  function naive.requests.respond(item, action, text)
    submitted = text or action
    respond(item, action, text)
  end
]])
local function questionnaire(id)
  local pages = {
    { title = "Which export format should we use for the weekly activity report?", write = true, options = {
      { label = "CSV", detail = "For spreadsheets" }, { label = "JSON", detail = "Nested data" },
      { label = "PDF", detail = "Ready to print" }, { label = "Markdown", detail = "Easy to edit" },
    } },
    { title = "Who should receive the report?", write = true, options = {} },
    { title = "Which timezone?", options = { { label = "UTC" }, { label = "Local" } } },
  }
  questions:notify("request", { session = 1, request = {
    id = id, kind = "question", title = pages[1].title, data = { questions = pages, skip = true },
    actions = { { id = "submit", label = "Submit" }, { id = "decline", label = "Cancel" } },
  } })
end
questionnaire("first")
for _, size in ipairs({ { 96, 21 }, { 48, 15 } }) do
  questions:resize(size[1], size[2])
  local text = questions:screen()
  assert(text:find("1/3") and text:find("report?", 1, true) and text:find("CSV +JSON +PDF +Markdown"), text)
  assert(not text:find("Easy to edit") and not text:find("<leader>r"), text)
end
-- Repaint a pending batch in place, including the clickable space around a choice.
local function question_colors()
  local cells = {}
  for x, y, symbol, _, bg in questions:cells() do
    if y == 9 then
      if x == 1 then assert(symbol == " ", "Unexpected left border") end
      cells[x] = bg
    end
  end
  assert(cells[0] ~= cells[1] and cells[1] == cells[2] and cells[2] ~= cells[3])
  assert(cells[3] == cells[4] and cells[3] == cells[31])
  return cells[2], cells[3]
end
local dark, dark_choice = question_colors()
questions:feed(":colorscheme paper<CR>")
local light, light_choice = question_colors()
assert(light ~= dark and light_choice ~= dark_choice)
questions:lua([[naive.colorscheme("naive", { overrides = {
  question = { bg = "#123456" }, ["question.choice"] = { bg = "#654321" },
} })]])
local panel, choice = question_colors()
assert(panel == "#123456" and choice == "#654321")
-- An inline choice starts the same editable batch. Nothing is sent before the last page.
questions:click(31, 9)
assert(questions:screen():find("Question 2 of 3") and questions:screen():find("Type your answer…"), questions:screen())
questions:feed("<CR>")
assert(questions:screen():find("Question 2 of 3"))
questions:type("Equipo de diseño")
questions:feed("<S-Tab>")
questions:resize(96, 24)
local first = questions:screen()
assert(first:find("› 4  Markdown") and first:find("Easy to edit"), first)
assert(first:find("Write your own answer…") and not first:find("Other…") and not first:find("Filter…"))
questions:type("Parquet")
assert(questions:screen():find("Nested data") and not questions:screen():find("› 4"))
questions:feed("<CR>")
assert(questions:inspect().dialog == "Equipo de diseño")
questions:feed("<Esc>")
assert(questions:inspect().mode == "Normal" and questions:inspect().dialog == "Equipo de diseño")
questions:feed("<Esc>")
assert(questions:screen():find("2/3") and questions:screen():find("keep my draft"), questions:screen())
questions:feed("<leader>r")
assert(questions:inspect().dialog == "Equipo de diseño")
questions:feed("<S-Tab>")
assert(questions:inspect().dialog == "Parquet")
questions:feed("<CR><CR>")
assert(questions:screen():find("Submit") and not questions:screen():find("Write your own answer…"))
assert(questions:lua("=submitted == nil") == "true")
questions:feed("<Down><CR>")
assert(questions:lua([=[=submitted == '["Parquet","Equipo de diseño",2]']=]) == "true")
assert(questions:screen():find("keep my draft") and not questions:screen():find("3/3"))

-- Normal mode navigates choices. Switching modes alone keeps the current answer.
questionnaire("second")
questions:feed("<leader>r")
assert(questions:inspect().mode == "Insert" and questions:screen():find("Esc normal"))
questions:feed("<Esc>")
assert(questions:screen():find("› 1  CSV") and questions:screen():find("Esc close"))
questions:feed("2j")
assert(questions:screen():find("› 3  PDF"))
questions:feed("ki")
assert(questions:inspect().mode == "Insert" and questions:screen():find("› 2  JSON"))
questions:feed("<Esc><CR><C-s>2<CR>")
assert(questions:lua([=[=submitted == '[2,false,2]']=]) == "true", questions:screen())

-- A leading digit is text in Insert. Vim edits and undo use the same field.
questionnaire("third")
questions:feed("<leader>r2026<Space>weekly<Space>report<Esc>")
assert(questions:inspect().dialog == "2026 weekly report")
questions:feed("0wciwmonthly<Esc>")
assert(questions:inspect().dialog == "2026 monthly report")
questions:feed("0dw")
assert(questions:inspect().dialog == "monthly report")
questions:feed("u<C-c>")
assert(questions:screen():find("keep my draft"))
questions:feed("<leader>r")
assert(questions:inspect().dialog == "2026 monthly report")
questions:feed("<C-c>")
assert(questions:screen():find("keep my draft"))
questions:feed("<leader>r<Esc><CR><C-s><CR>")
assert(questions:lua([=[=submitted == '["2026 monthly report",false,1]']=]) == "true")

-- Unrelated questions remain separate. Plain action IDs still work for plugins.
for _, title in ipairs({ "Another format?", "Which theme?" }) do
  questions:notify("request", { session = 1, request = {
    id = title, kind = "question", title = title, actions = { { id = "default", label = "Default" } },
  } })
end
questions:feed("<leader>r")
assert(questions:screen():find("Pending requests"))
questions:type("Another")
questions:feed("<CR>")
assert(questions:screen():find("Another format") and not questions:screen():find("Pending requests"))
questions:feed("<CR>")
assert(questions:lua('=submitted == "default"') == "true")
assert(questions:screen():find("Which theme"))
questions:feed("<leader>r<CR>")

-- Approvals use the same card, but every dialog needs an explicit decision.
local approvals = naive.headless.new({ width = 48, height = 15 })
approvals:open("/work/chat")
approvals:submit("Check the build")
approvals:lua([[
  local respond = naive.requests.respond
  function naive.requests.respond(item, action, text)
    assert(text == nil)
    decision = item.id .. "/" .. action
    respond(item, action)
  end
]])
approvals:notify("approval", { session = 1, text = "Run tests?" })
local card = approvals:screen()
assert(card:find("Approve") and card:find("Decline") and card:find("Space r"), card)
approvals:feed("<leader>r<CR>")
assert(approvals:screen():find("Confirm") and approvals:lua("=decision == nil") == "true")
approvals:feed("j")
assert(approvals:screen():find("› 1  Approve"))
approvals:feed("<Esc><leader>r<CR>")
assert(approvals:lua("=decision == nil") == "true")
approvals:feed("k<CR>")
assert(approvals:lua('=decision == "approval-1/decline"') == "true")
approvals:notify("approval", { session = 1, text = "Run tests?" })
approvals:click(7, 9)
assert(approvals:lua('=decision == "approval-2/approve"') == "true")

local function permission(id, description, actions)
  approvals:notify("request", { session = 1, request = {
    id = id, kind = "approval", title = "Approval", description = description, actions = actions,
  } })
end
local decline = { id = "decline", label = "Decline" }
permission("cmd", [[echo **literal**
cat [file](path)
printf 'done']], {
  { id = "approve", label = "Approve" },
  { id = "approve_session", label = "Approve for this session" },
  decline,
})
assert(approvals:screen():find("Review →") and not approvals:screen():find("Approve"), approvals:screen())
approvals:resize(96, 24)
approvals:feed("<leader>r")
local command = approvals:screen()
assert(command:find("**literal**", 1, true) and command:find("[file](path)", 1, true), command)
assert(command:find("printf 'done'") and command:find("Approve for this session"))
approvals:feed("2<CR>")
assert(approvals:lua('=decision == "cmd/approve_session"') == "true")

-- The pending picker groups actions by request, including decline-only prompts.
permission("first", "Check settings", { { id = "approve", label = "Approve" }, decline })
permission("second", "Unsupported form", { decline })
approvals:feed("<leader>r")
assert(approvals:screen():find("2/2"), approvals:screen())
approvals:feed("<Down><CR>")
assert(approvals:screen():find("Unsupported form") and not approvals:screen():find("2  Decline"))
approvals:feed("1<CR>")
assert(approvals:lua('=decision == "second/decline"') == "true")
approvals:feed("<leader>ay")
assert(approvals:lua('=decision == "first/approve"') == "true")

local split = naive.headless.new({ width = 100, height = 24 })
split:open("/work/chat")
split:submit("Inspect")
split:notify("approval", { session = 1, text = "Run tests?" })
split:lua('naive.sessions.set_draft(1, "keep this draft")')
split:feed("<prefix>%")
local chat = pane(split, "Transcript").bounds
local shell = pane(split, "Terminal").bounds
assert(shell[1] == chat[1] + chat[3] and shell[4] == 23)
local draft = pane(split, "Prompt").bounds
assert(draft[1] == chat[1] and draft[3] == chat[3])
local card_text = {}
for x, y, symbol in split:cells() do
  if x >= chat[1] and x < chat[1] + chat[3] and y >= chat[2] + chat[4] and y < draft[2] then
    card_text[#card_text + 1] = symbol
  end
end
assert(table.concat(card_text):find("Run tests?"), split:screen())
assert(split:screen():find("Codex"))
split:feed("<C-h>")
assert(split:inspect().focused == pane(split, "Transcript").id)
split:feed("<C-l>")
assert(split:inspect().focused == pane(split, "Terminal").id and split:inspect().mode == "Terminal")
split:feed("<prefix>wz")
assert(not pane(split, "Prompt") and not split:screen():find("Run tests?"))
assert(not split:screen():find("Codex") and not split:screen():find("keep this draft"))
split:feed("<prefix>wz")
assert(split:screen():find("keep this draft") and split:screen():find("Run tests?"))

local below = naive.headless.new({ width = 60, height = 24 })
below:open("/work/chat")
below:feed('<prefix>"')
local prompt = pane(below, "Prompt")
assert(prompt.bounds[2] + prompt.bounds[4] <= pane(below, "Terminal").bounds[2])
below:feed("<C-k>")
assert(below:inspect().focused == prompt.id)
below:feed("<C-j>")
local upper = pane(below, "Terminal").id
assert(below:inspect().focused == upper)
below:feed('<prefix>"')
local lower = below:inspect().focused
assert(lower ~= upper)
below:feed("<C-k>")
assert(below:inspect().focused == upper and below:inspect().mode == "Terminal")
below:feed("<C-j>")
assert(below:inspect().focused == lower and below:inspect().mode == "Terminal")

-- Terminal mappings are independent and can replace themselves during dispatch.
local mapped = naive.headless.new({ width = 100, height = 24 })
mapped:open("/work/chat")
mapped:lua([[
  naive.keymap.del("t", "<C-h>")
  naive.keymap.set("t", "<C-b>", function()
    naive.keymap.set("t", "<C-b>", "panels.left")
    called = true
  end)
]])
mapped:feed("<prefix>%<C-b>")
assert(mapped:lua("=called") == "true" and mapped:inspect().mode == "Terminal")
mapped:feed("<C-b>")
assert(mapped:inspect().focused == pane(mapped, "Transcript").id)
mapped:feed("<C-h>")
assert(mapped:inspect().focused == pane(mapped, "Sessions").id)

-- Two views of the same stream share one draft, attached to the last focused view.
local views = naive.headless.new({ width = 60, height = 18 })
views:open("/work/chat")
views:submit("Inspect")
views:notify("reply", { session = 1, text = "Hello" })
views:feed("<Esc><leader>wv")
local right = pane(views, "Prompt")
assert(right.bounds[1] == 30 and right.bounds[3] == 30)
views:feed("<C-h>")
local left = pane(views, "Prompt")
assert(left.id == right.id and left.bounds[1] == 0 and left.bounds[3] == 30)

-- A replacement layout can put controls on terminals and leave chats untouched.
local custom = naive.headless.new({ width = 60, height = 20 })
custom:open("/work/tool")
custom:lua([[
  local ui = naive.ui
  require("naive.defaults").setup {
    transcript = function(ctx)
      return ui.windows {
        key = "review", resource = ctx.session.conversation,
        render = function(win, visible)
          if win.resource == ctx.session.conversation then return win:view() end
          local label = ("%dx%d / %d"):format(win.width, win.height, #visible)
          if win.focused then label = "Active " .. label end
          return ui.column { ui.text({ label }, { height = 1 }), win:view() }
        end,
      }
    end,
  }
]])
custom:feed("<prefix>%")
assert(custom:screen():find("Active 30x19 / 2"), custom:screen())
assert(not pane(custom, "Prompt") and pane(custom, "Terminal").bounds[2] == 1)
custom:feed("<prefix>wz")
assert(custom:screen():find("Active 60x19 / 1"), custom:screen())

-- Passive notifications leave the editor focused.
local alerts = naive.headless.new({ width = 80, height = 20 })
alerts:open("/work/alpha")
alerts:submit("Review")
alerts:notify("reply", { session = 1, text = "Ready" })
alerts:wait(30)
assert(alerts:screen():find("✓ Agent finished", 1, true), alerts:screen())
alerts:feed("<Esc>i")
local focus = alerts:inspect().focused
alerts:lua([[
  local ui = naive.ui
  progress = naive.notify(ui.column {
    height = 2, ui.text("Indexing"), ui.text({ { ui.span("3 files", "muted") } }),
  }, { width = 15, kind = "loading" })
]])
assert(alerts:screen():find("Indexing") and alerts:screen():find("3 files"))
alerts:type("draft")
assert(alerts:inspect().focused == focus and alerts:screen():find("draft"))
alerts:resize(32, 10)
assert(alerts:screen():find("Indexing"))
alerts:lua('progress:update("Indexed", { kind = "success", duration = 100 })')
assert(alerts:screen():find("✓ Indexed", 1, true))
alerts:wait(150)
assert(not alerts:screen():find("Indexed"))

-- A notification received while picking a session gets its full lifetime on first display.
local floats = naive.headless.new({ width = 80, height = 24 })
floats:open("/work/pickers")
floats:feed("<Esc><leader>s")
assert(floats:inspect().dialog)
floats:lua('naive.notify("Build finished", { duration = 100 })')
floats:wait(150)
assert(not floats:screen():find("Build finished"))
floats:feed("<Esc><Esc>")
assert(floats:screen():find("Build finished"), floats:screen())
floats:wait(150)
assert(not floats:screen():find("Build finished"))

-- Only active actions appear in the footer. A key pressed during loading
-- still applies to the selected match when the items arrive.
floats:lua([[
  naive.ui.select(function(done) load_items = done end, {
    actions = {
      { key = "<C-y>", desc = "copy", run = function(item) copied = item end },
    },
    keys = { i = { ["<C-y>"] = false } },
  }, function() error("unexpected default choice") end)
]])
assert(not floats:screen():find("Ctrl-y copy", 1, true))
floats:feed("sec<Esc>")
assert(floats:screen():find("Ctrl-y copy", 1, true), floats:screen())
floats:feed("<C-y>")
assert(floats:inspect().dialog == "sec")
floats:lua('load_items({ "first", "second" })')
assert(floats:lua("=copied") == '"second"')

-- Independent plugins can pin hints without displacing the bundled key preview.
floats:lua([[
  local ui = naive.ui
  unpin = ui.float {
    focusable = false, anchor = "top-right", x = 1, width = 12, height = 1,
    view = ui.text("Pinned hint"),
  }
]])
floats:feed("<leader>")
floats:wait(350)
assert(floats:screen():find("Pinned hint") and floats:screen():find("+ Windows", 1, true), floats:screen())
floats:resize(54, 10)
assert(floats:screen():find("Pinned hint"))
floats:feed("<Esc>")
floats:lua("unpin()")
assert(not floats:screen():find("Pinned hint"))

-- Complete a file and a session, then read the selected conversation across projects.
local mentions = naive.headless.new()
mentions:open("/work/alpha")
mentions:submit("Review the picker")
mentions:notify("reply", { session = 1, text = "Looks good" })
mentions:open("/work/beta")
mentions:lua([[
  naive.fs.index = function(cwd)
    assert(cwd == "/work/beta")
    return function(query)
      if query == "main" then return { "src/main.lua" } end
      return {}
    end
  end
]])
mentions:feed("<Esc>i")
mentions:type("Compare @main")
eventually(mentions, function() return mentions:screen():find("main.lua", 1, true) end)
mentions:feed("<Tab>")
mentions:type("with @picker")
assert(mentions:screen():find("Session · alpha", 1, true), mentions:screen())
mentions:feed("<Tab>")
local function check_mention()
  local screen = mentions:screen()
  assert(screen:find("Compare src/main.lua with @Review the picker", 1, true), screen)
  assert(not screen:find("session:", 1, true), screen)
end
check_mention()
mentions:lua("naive.bo.conceallevel = 0")
assert(mentions:screen():find("](session:", 1, true), mentions:screen())
mentions:lua("naive.bo.conceallevel = nil")
check_mention()
mentions:feed("<Left><Left>")
assert(mentions:screen():find("](session:", 1, true), mentions:screen())
mentions:lua("naive.bo.concealcursor = 'i'")
check_mention()
mentions:feed("<Esc>")
assert(mentions:screen():find("](session:", 1, true), mentions:screen())
mentions:lua("naive.bo.concealcursor = 'ni'")
check_mention()
mentions:feed("v")
assert(mentions:screen():find("](session:", 1, true), mentions:screen())
mentions:feed("<Esc>A")
mentions:lua("naive.bo.concealcursor = nil")
check_mention()
mentions:feed("<Esc>u")
assert(mentions:screen():find("Compare src/main.lua with @picker", 1, true), mentions:screen())
mentions:feed("<C-r>A")
check_mention()
mentions:feed("<CR>")
mentions:lua([[
  local source, caller = table.unpack(naive.sessions.list())
  assert(naive.sessions.turns(caller.id)[1].prompt == "Compare src/main.lua with @[Review the picker](session:" .. source.uuid .. ") ")
  local result = naive.tools.call(caller, nil, "read_session", { session_id = source.uuid, all_projects = true })
  assert(result.turns[1].text == "User: Review the picker\nAssistant: Looks good", result.turns[1].text)
]])

-- Completing a reference in a task must leave the parent turn running.
local tasks = naive.headless.new()
tasks:open("/work/example")
tasks:feed("<Esc>i")
tasks:type("@cl")
assert(not tasks:screen():lower():find("background task"), tasks:screen())
tasks:feed("<Tab>")
tasks:type("Compare with @co")
tasks:feed("<Tab><CR>")
assert(tasks:inspect().sessions == 1, tasks:screen())
tasks:lua([[
  local session = naive.sessions.list()[1]
  assert(naive.sessions.turns(session.id)[1].prompt == "@claude Compare with @codex ")
]])
tasks:lua([[
  local system = naive.system
  naive.system = function(argv, opts, done)
    if argv[1] ~= "gh" then return system(argv, opts, done) end
    done({ code = 0, stdout = '[{"number":2,"title":"Add tabs","url":"https://github.com/demo/app/pull/2"}]' })
  end
]])
tasks:feed("<Esc>i")
tasks:type("/spa")
tasks:feed("<Tab>")
tasks:feed("<C-n>")
assert(tasks:screen():find("▌ /spawn codex", 1, true), tasks:screen())
tasks:feed("<C-p>")
assert(tasks:screen():find("▌ /spawn claude", 1, true), tasks:screen())
tasks:feed("<Tab>")
tasks:type("Review with @co")
assert(tasks:screen():find("▌ @codex", 1, true), tasks:screen())
assert(not tasks:screen():lower():find("background task"), tasks:screen())
tasks:feed("<Tab>")
assert(not tasks:screen():lower():find("background task"), tasks:screen())
tasks:feed("<C-n>")
tasks:type("#pr:2")
eventually(tasks, function() return tasks:screen():find("Add tabs") end)
tasks:feed("<Tab><CR>")
assert(tasks:inspect().session == 1 and tasks:inspect().sessions == 2, tasks:screen())
tasks:lua([[
  local parent, child = table.unpack(naive.sessions.list())
  assert(parent.busy and not parent.has_draft)
  assert(child.busy and child.provider == "claude" and child.parent == parent.id)
  assert(naive.sessions.turns(child.id)[1].prompt == "Review with @codex \nhttps://github.com/demo/app/pull/2 ")
]])
tasks:notify("reply", { session = 2, text = "Review complete" })
tasks:notify("reply", { session = 1, text = "Parent complete" })
assert(tasks:screen():find("Parent complete"))

-- The command line can launch a task without consuming the parent draft.
tasks:feed("<Esc>i")
tasks:type("Keep this draft")
tasks:feed("<Esc>:spawn codex Check tests<CR>")
tasks:lua([[
  local parent, _, child = table.unpack(naive.sessions.list())
  assert(naive.sessions.draft(parent.id) == "Keep this draft")
  assert(child.parent == parent.id and naive.sessions.turns(child.id)[1].prompt == "Check tests")
]])

-- Split shortcuts are local to the subagent plugin.
tasks:lua([[
  local keys = require("naive.subagents").keys
  keys.right, keys.below = "<C-y>", nil
]])
tasks:feed("<leader>as")
local hints = tasks:screen()
assert(hints:find("Ctrl-y right", 1, true), hints)
assert(not hints:find("Ctrl-v", 1, true) and not hints:find("Ctrl-s", 1, true), hints)
tasks:feed("Check tests<C-y>")
assert(tasks:inspect().session == 3 and tasks:screen():find("Subagent"), tasks:screen())

local function agent_picker(width, height)
  local app = naive.headless.new({ width = width, height = height })
  app:open("/work/alpha")
  app:submit("Review token rotation")
  app:notify("agent", { session = 1, text = "Trace expiry" })
  app:notify("agent", { session = 1, text = "Check tests" })
  app:feed("<Esc><leader>as")
  return app
end

-- Reopening a running conversation preserves the draft and the live turn.
do
  local app = agent_picker(120, 24)
  assert(app:screen():find("Trace expiry") and app:screen():find("Check tests"))
  app:feed("expiry<CR>")
  assert(app:screen():find("Subagent") and app:inspect().session == 2, app:screen())
  assert(not app:screen():find("Subagent ·", 1, true), app:screen())
  app:feed("i")
  app:type("Keep my draft")
  app:feed("<prefix>ab")
  assert(app:inspect().session == 1)
  app:feed("<C-k>ggj<leader>wv")
  assert(app:screen():find("Keep my draft") and app:screen():find("Review token rotation"), app:screen())
  assert(app:inspect().sessions == 2)
  app:feed("<C-h>")
  assert(app:inspect().session == 1)
  app:feed("<C-l>")
  assert(app:inspect().session == 2)
  app:feed("<leader>wc")
  assert(app:inspect().session == 1)
  app:feed("ggj<CR>")
  assert(app:inspect().session == 2)
  app:resize(46, 14)
  assert(app:screen():find("Subagent") and app:screen():find("Keep my draft"), app:screen())
  app:notify("reply", { session = 2, text = "Child finished" })
  app:feed("i<CR>")
  assert(app:screen():find("Child finished") and app:screen():find("Keep my draft"), app:screen())
  app:feed("<prefix>ab")
  assert(not app:screen():find("Child finished") and not app:screen():find("Keep my draft"))
end

-- Ordinary focus keeps the local history. Explicitly reopening the child
-- can join a turn that the simulated provider now reports as running.
do
  local app = agent_picker(120, 24)
  app:feed("expiry<CR>")
  app:notify("reply", { session = 2, text = "Saved reply" })
  app:feed("<leader>ab")
  app:lua("naive.sessions.focus(2)")
  assert(app:screen():find("Saved reply") and app:lua("=naive.sessions.list()[2].busy") == "false")
  app:feed("<leader>ab<leader>asexpiry<CR>")
  assert(app:inspect().sessions == 2 and app:inspect().session == 2, app:screen())
  assert(app:lua("=naive.sessions.list()[2].busy") == "true")
  app:notify("reply", { session = 2, text = "Resumed reply" })
  assert(app:screen():find("Resumed reply"), app:screen())
end

-- Filter or move in either picker mode. The split and composer follow the selection.
for _, step in ipairs({
  { "check tests<C-v>", 1 }, { "<Esc>j<C-s>", 2 },
  { "<C-n><C-s>", 2 }, { "tests<Esc><C-v>", 1 },
}) do
  local app = agent_picker(130, 30)
  app:feed(step[1])
  local state, axis = app:inspect(), step[2]
  assert(state.session == 2 and state.dialog == naive.json.null and app:screen():find("› Check tests"), app:screen())
  local parent, child, composer
  for _, win in ipairs(state.windows) do
    if win.key == "composer" then composer = win end
    if win.resource ~= naive.json.null and win.resource.kind == "conversation" then
      if win.resource.session == 1 then parent = win end
      if win.resource.session == 2 then child = win end
    end
  end
  assert(not app:screen():find(" · live", 1, true), app:screen())
  assert(child.bounds[axis] >= parent.bounds[axis] + parent.bounds[axis + 2], app:screen())
  assert(child.id == state.focused and composer.resource.session == 2)
  assert(composer.bounds[2] + composer.bounds[4] == state.size[2] - 1, app:screen())
  assert(not app:screen():find("Subagent ·", 1, true), app:screen())
end

-- The global status line follows focus even when the two runs differ.
do
  local app = agent_picker(130, 25)
  local function status()
    return app:screen():match("([^\n]+)\n?$")
  end
  app:feed("tests<C-v>")
  app:notify("reply", { session = 2, text = "Tests passed" })
  assert(status():find("Done") and status():find("1 running"), app:screen())
  app:feed("<C-h>")
  assert(status():find("Working") and not status():find("1 running"), app:screen())
  app:feed("<C-l>")
  assert(status():find("Done") and status():find("Codex"), app:screen())
end
do
  local app = agent_picker(130, 30)
  app:feed("zzz<C-v>")
  assert(app:inspect().dialog == "zzz" and app:inspect().sessions == 1)
end
