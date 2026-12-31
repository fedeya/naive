do
  local app = naive.headless.new { width = 120, height = 30 }
  app:open("/work/custom")
  app:lua([[
    W, ui = naive.windows, naive.ui
    pair = { { key = "first", resource = W.current().resource } }
    custom = { name = "example.pair" }
    function custom.open(resource, opts, primary)
      assert(opts.split == "right" and not primary)
      pair[2] = { key = "second", resource = resource, initial = opts.state }
      W.track(pair[2])
      ui.redraw()
      return true
    end
    function custom.close(win)
      assert(win.group == "second")
      W.untrack(pair[2])
      W.release(pair[2].key)
      pair[2] = nil
      ui.redraw()
      return true
    end
    function custom.place(win, mode)
      assert(win.group == "first" or win.group == "second")
      pair.direction = mode
      ui.redraw()
      return true
    end
    function custom.action(action)
      if action == "swap" then pair[1], pair[2] = pair[2], pair[1]
      elseif action == "zoom" then pair.zoom = not pair.zoom
      else error(action) end
      ui.redraw()
      return true
    end
    function custom.decorate(win) win.zoomed = pair.zoom end
    function custom.save(session, encode)
      return { view = encode(pair[2]), direction = pair.direction }
    end
    function custom.restore(session, saved, decode)
      local view = assert(decode(saved.view))
      view.key = "second"
      pair[2], pair.direction = view, saved.direction
      W.track(view)
      ui.redraw()
    end
    ui.root(function()
      local function leaf(i) return ui.windows {key=pair[i].key,resource=pair[i].resource} end
      if not pair[2] or pair.zoom then return leaf(1) end
      return ui.split {key="demo", direction=pair.direction, leaf(1), leaf(2)}
    end, custom)
    naive.resources.register("example", {
      open = function() return { render = function(win) return ui.text(win.state.label) end } end,
      save = function(state) return state.label end,
      restore = function(uri, label) return {state={label=label .. " restored"}} end,
    })
  ]])
  app:lua([[
    W.open(naive.resources.get_or_create {uri="example://report"}, {split="right",state={label="Report"}})
  ]])
  assert(app:screen():find("Report", 1, true), app:screen())
  app:lua([[second = W.find{group="second"}.id; W.place(second, {split="down"})]])
  app:lua([[assert(pair.direction=="down" and W.get(second).height < 30); W.move("right")]])
  app:lua([[assert(pair.direction=="right" and W.get(second).width < 120); W.swap()]])
  app:lua([[assert(pair[1].key=="second"); W.zoom()]])
  app:lua([[assert(W.get(second).zoomed and not W.find{group="first"}.visible); W.zoom()]])
  app:lua([[W.swap()]])
  local data = assert(app:pack_restart())
  app:lua([[W.close(second)]])
  assert(not app:screen():find("Report", 1, true))
  app:lua([[custom.name = "example.other"]])
  app:unpack_restart(data)
  app:wait(60)
  app:lua([[assert(not pair[2]); custom.name = "example.pair"]])
  app:unpack_restart(data)
  app:wait(60)
  assert(app:screen():find("Report restored", 1, true), app:screen())
end

do
  local app = naive.headless.new()
  app:open("/work/first")
  app:lua([[
    ui = naive.ui
    original = ui.root()
    ui.root(function(ctx)
      return ui.windows {key="custom:" .. ctx.active, resource=ctx.session.conversation}
    end, {})
  ]])
  app:open("/work/second")
  app:lua([[
    second = naive.sessions.list({active=true})[1]
    assert(second.id == 2 and naive.windows.current().resource == second.conversation)
    assert(not naive.tabs.tree(second.id))
    ui.root(original, naive.tabs.layout)
  ]])
  app:lua([[
    local win = naive.windows.current()
    assert(win.resource == second.conversation, "restored " .. win.group .. " instead of session 2")
  ]])
end

local function eventually(app, ready)
  for _ = 1, 20 do
    app:wait(10)
    if ready() then return end
  end
  error(app:screen())
end

do
  local app = naive.headless.new()
  app:open("/work/project")
  app:feed("<Esc>iquestion<Esc>q")
  assert(app:inspect().mode == "Normal")
  app:lua([[
    local ok = naive.try_action(function()
      naive.windows.split("right")
      error("cancel")
    end)
    assert(not ok)
  ]])
  assert(app:lua("=#naive.windows.list()") == "1")
  app:feed(":vsplit<CR>")
  assert(app:lua("=#naive.windows.list()") == "2")
  app:feed(":q<CR>")
  assert(app:lua("=#naive.windows.list()") == "1")
  app:feed(":q<CR>")
  assert(app:inspect().session == 1)
  assert(app:lua('=naive.sessions.draft(1)') == '"question"')
end

do
  local app = naive.headless.new()
  app:open("/work/home")
  app:feed("<Esc>:vsplit<CR><C-h>:q<CR>")
  app:lua([[
    W,T=naive.windows,naive.tabs
    survivor=W.current()
    assert(survivor.resource.kind=="conversation" and not T.shell_only(1))
    assert(T.list(1)[1].key==nil)
    T.agent()
  ]])
  app:lua("assert(W.current().id==survivor.id and #W.list()==1)")
  app:feed("<Esc>:vsplit<CR><C-w>z")
  app:lua("assert(W.current().zoomed); W.close(survivor.id)")
  app:lua("assert(not W.current().zoomed and not T.tree().zoomed and not T.shell_only(1))")
end

do
  local app = naive.headless.new { width = 140, height = 30 }
  app:open("/work/maximized")
  app:feed("<Esc>:vsplit<CR>")
  app:lua([[
    W, T = naive.windows, naive.tabs
    first = W.current().id
    W.open(W.current().resource, {tab=true})
  ]])
  app:feed(":vsplit<CR>")
  app:lua([[
    second = W.current().id
    W.place(second, {maximized=true})
  ]])
  app:lua([[assert(W.current().zoomed); W.place(first, {maximized=true})]])
  app:lua([[
    assert(W.current().id == first and W.current().zoomed)
    local resource = naive.resources.create {
      render = function(win) return naive.ui.document {key="log", buffer=win.primary} end,
    }
    W.open(naive.buffers.get_or_create(resource, "log"), {float=true})
  ]])
  app:lua([[assert(W.current().floating); overlay = W.current().id; T.select(2)]])
  app:lua([[assert(W.current().id == second and W.current().zoomed); W.close(overlay)]])
  app:lua([[assert(W.current().id == second and W.current().zoomed); T.select(1)]])
  app:lua([[assert(W.current().id == first and W.current().zoomed); W.place(first, {split="down"})]])
  app:lua([[assert(not W.current().zoomed); T.select(2)]])
  app:lua([[assert(W.current().id == second and W.current().zoomed); T.select(1)]])
  app:lua([[assert(not W.current().zoomed); W.close(second)]])
  app:lua([[assert(not W.current().zoomed); T.select(2)]])
  app:lua([[assert(not W.current().zoomed and not T.tree().zoomed)]])
end

do
  local app = naive.headless.new()
  app:open("/work/reveal")
  app:feed("<Esc>")
  app:lua([[
    W = naive.windows
    sibling = W.current().id
    W.open(W.current().resource, {maximized=true})
  ]])
  app:lua([[assert(W.current().zoomed); W.focus(sibling)]])
  app:lua([[assert(not W.current().zoomed); W.open(W.current().resource, {tab=true})]])
  app:lua([[naive.tabs.select(1)]])
  app:lua([[assert(W.current().id == sibling and not naive.tabs.tree().zoomed)]])
end

do
  local app = naive.headless.new()
  app:open("/work/guard")
  app:feed("<Esc><prefix>%<C-h><C-w>z")
  app:lua([[
    W=naive.windows
    local term = naive.terminals.list()[1].resource
    local tree = naive.tabs.tree()
    local ok, err = pcall(tree.adopt, tree, "duplicate", W.current().group, "right", term)
    assert(not ok and tostring(err):find("duplicate terminal") and not tree:get("duplicate"))
    ok, err = pcall(W.set_resource, W.current().id, term)
    assert(not ok and tostring(err):find("duplicate terminal"), tostring(err))
  ]])
  app:feed("<C-w>z")
  app:lua("assert(#W.list()==2 and W.current().resource.kind=='conversation')")
end

do
  local app = naive.headless.new()
  app:open("/work/wrapper")
  app:lua([[
    local ui = naive.ui
    local default = ui.root()
    ui.root(function(ctx) return default(ctx) end)
  ]])
  app:feed("<Esc>:vsplit<CR>")
  app:lua([[
    local a,b=table.unpack(naive.windows.list())
    assert(naive.ui.layout_owner == naive.tabs.layout and a.group~=b.group)
    assert(naive.tabs.tree():parent(a.group)==naive.tabs.tree():parent(b.group))
  ]])
end

do
  local app = naive.headless.new()
  app:open("/work/lifecycle")
  app:lua([[
    W=naive.windows
    W.opened:on(function(e) opened=e end)
    W.closed:on(function(e) closed=e end)
    W.open(W.current().resource,{tab=true})
  ]])
  eventually(app, function() return app:lua("=opened~=nil")=="true" end)
  app:lua([[
    local id=W.current().id
    assert(opened.session==1 and opened.key==W.current().group)
    local resource=naive.resources.create {title="Replacement",render=function(win)
      return naive.ui.document {key="replacement",buffer=naive.buffers.get_or_create(win.resource,"primary")}
    end}
    initial={position=42}
    W.open(resource,{replace=id,state=initial})
  ]])
  app:lua("assert(W.current().state==initial); W.close()")
  eventually(app, function() return app:lua("=closed~=nil")=="true" end)
  app:lua("assert(closed.key==opened.key and closed.session==opened.session)")
end

do
  local app = naive.headless.new()
  app:open("/work/neighbor")
  app:feed("<Esc><prefix>c")
  app:lua("first_shell = naive.windows.current().id")
  app:feed("<prefix>c<prefix>1<prefix>X")
  app:lua("assert(naive.tabs.count() == 2 and naive.windows.current().id == first_shell)")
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

assert(a:lua("probe = 12; print('hi'); return naive.projects.current()") == 'hi\n"/work/project"')
assert(a:lua("=probe") == "12" and b:lua("=probe") == "nil")
a:lua("naive.defer(0, function() probe = 13 end)")
a:wait(0)
assert(a:lua("=probe") == "13")
local before = #a:inspect().windows
a:lua("naive.windows.split('right')")
assert(#a:inspect().windows == before + 1)
a:lua("naive.projects.open('/work/other')")
assert(a:lua("=naive.projects.current()") == '"/work/other"')

local sidebar = naive.headless.new()
sidebar:open("/work/first")
local original = sidebar:inspect()
sidebar:input({ Mouse = { kind = { Down = "Right" }, column = 5, row = 3, modifiers = "" } })
local after = sidebar:inspect()
assert(after.dialog == original.dialog and after.focused == original.focused)
sidebar:click(28, 0)
assert(not sidebar:screen():find("Choose project"))
sidebar:click(28, 1)
assert(sidebar:screen():find("Choose project"))

local sessions = naive.headless.new({ width = 80, height = 12 })
sessions:lua("require('naive.sessions').group = function() return 'work', 'work' end")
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
  local at = sessions:lua("=naive.ui.document_state(naive.ui.cursor().list).cursor.item"):gsub('[%s"]', "")
  assert(at == tostring(step[2]), step[1] .. " " .. at .. "\n" .. sessions:screen())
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
ui:feed("<C-w>z")
assert(ui:screen():find("zoom") and not ui:screen():find("live"), ui:screen())

local history = naive.headless.new({ width = 132, height = 16 })
history:open("/work/history")
history:submit("Review the changes")
history:notify("reply", { session = 1, text = ("Earlier line\n"):rep(26) })
history:submit("Run the tests")
history:lua("naive.windows.split('right')")
local focused = history:inspect().focused
assert(not history:screen():find("reading"), history:screen())
history:scroll(45, 5, "up")
history:scroll(45, 5, "up")
assert(history:screen():find("reading"), history:screen())
assert(history:screen():match("^[^\n]*reading") and not history:screen():match("\n.*reading"), history:screen())
assert(not history:screen():find("New messages"))
history:notify("reply", { session = 1, text = "All tests passed" })
assert(select(2, history:screen():gsub("New messages", "")) == 1)
assert(not history:screen():match("\n.*reading"), history:screen())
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

local short = naive.headless.new({ width = 100, height = 24 })
short:open("/work/short")
short:submit("Check the build")
short:notify("reply", { session = 1, text = "Build passed" })
short:submit("Run the tests")
short:feed("<Esc><C-k>kk")
short:notify("reply", { session = 1, text = "All tests passed" })
assert(short:screen():find("All tests passed"))
assert(not short:screen():find("New messages") and not short:screen():find("reading"), short:screen())
short:submit("List the files")
short:notify("reply", { session = 1, text = ("A file\n"):rep(40) .. "Last file" })
assert(short:screen():find("Last file"), short:screen())
assert(not short:screen():find("New messages"), short:screen())

local stop = naive.headless.new()
stop:open("/work/background")
stop:submit("Keep working")
stop:open("/work/current")
for _, keys in ipairs({ "<prefix>x", "<Esc>gax", "<Esc>:interrupt<CR>", "<C-c>" }) do
  stop:submit("Check this")
  stop:feed("<Esc>idraft")
  assert(stop:screen():find("Ctrl-a x interrupt", 1, true), stop:screen())
  if keys == "<C-c>" then
    stop:feed("<C-c>v<C-c>d<C-c><leader><C-c>")
    assert(stop:inspect().mode == "Normal")
    stop:lua('assert(naive.sessions.turns(2, { last = 1 })[1].status == "working")')
  end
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

local function full_width(opts)
  local app = naive.headless.new(opts)
  app:lua("naive.g.hide_sidebar = true")
  return app
end

local pending = full_width({ width = 60, height = 14 })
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

local links = naive.headless.new({ width = 80, height = 20 })
links:open("/work/links")
links:lua([[
  require("naive.editor").open = function(path, position)
    opened = path .. ":" .. position.line
    return true
  end
  naive.system = function(argv)
    if argv[1] == "uname" then return { code = 0, stdout = "Darwin\n" } end
    if argv[1] == "sh" then return { code = 0, stdout = "text\n" } end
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
click_glyph("G", '"/work/links/docs/start.md:4"')
click_glyph("G", "nil", -1)
click_glyph("F", '"/work/links/src/File.rs:3"')
click_glyph("Z", '"' .. url .. '"')
click_glyph("Z", "nil", 1)
click_glyph("W", '"https://example.org/Q"')
click_glyph("Q", '"https://example.org/Q"')
click_glyph("Q", "nil", 1)
links:resize(110, 24)
click_glyph("Z", '"' .. url .. '"')

local board = naive.headless.new({ width = 100, height = 24 })
board:open("/work/project")
board:feed("i")
board:type("unfinished")
board:lua([[
  require("naive.checkouts").create = function(path, done) done({ cwd = path .. "-tree" }) end
  results = {}
  local tasks = { { "/work/api", "Fix the login" }, { "/work/web", "Update the logo" } }
  local function launch(index)
    local task = tasks[index]
    if not task then return end
    naive.sessions.create({
      cwd = task[1], prompt = task[2], title = "Task " .. index, links = { ["board:task"] = tostring(index) },
      background = true, prepare = index == 2,
    }, function(session, reason)
      results[index] = assert(session, reason).uuid
      launch(index + 1)
    end)
  end
  launch(1)
]])
board:type(" draft")
board:lua([[
  local sessions = naive.sessions.list()
  assert(#sessions == 3 and sessions[1].active)
  for index, cwd in ipairs({ "/work/api", "/work/web-tree" }) do
    local session = sessions[index + 1]
    assert(session.uuid == results[index] and session.cwd == cwd and not session.parent)
    assert(session.title == "Task " .. index and session.links["board:task"] == tostring(index))
    assert(naive.sessions.turns(session.id)[1].status == "working")
  end
  assert(sessions[3].root == "/work/web")
  assert(naive.sessions.turns(sessions[3].id)[1].prompt == "Update the logo")
  assert(naive.sessions.draft(1) == "unfinished draft")
  for _, field in ipairs({ "consume", "detached" }) do
    assert(not pcall(naive.sessions.create, { cwd = "/work/api", [field] = "x" }))
  end
]])
board:lua([[naive.sessions.create({ cwd = "/work/api", prompt = "Look at this" })]])
assert(board:inspect().session == 4 and board:screen():find("Look at this", 1, true), board:screen())

local lead = naive.headless.new({ width = 160, height = 30 })
lead:open("/work/project")
lead:submit("Delegate the review")
lead:lua([[
  naive.sessions.create({ parent = 1, background = true, prompt = "Read the parser", title = "Review parser",
    links = { ["naive:subagent"] = "spawn" } })
]])
local task = lead:lua("return naive.sessions.list()[2].uuid"):match('"(.-)"')
lead:notify("task", { session = 1, id = "0-0", text = "Deleted task" })
lead:notify("task", { session = 1, id = task, text = "Review parser" })
lead:notify("reply", { session = 1, text = "Delegated" })
assert(lead:lua("=#require('naive.subagents').list(1)") == "1")
local function anchored(position)
  return lead:lua("=(naive.windows.current() or {}).anchor_item") == tostring(position)
end
local function select_row(position)
  lead:lua("naive.sessions.focus(1)")
  lead:feed("<Esc><C-w>kG")
  for _ = 1, 12 do
    if anchored(position) then return end
    lead:feed("k")
  end
  error(lead:screen())
end
select_row(1)
lead:feed("<CR>")
assert(lead:screen():find("Conversation no longer exists"), lead:screen())
assert(lead:inspect().session == 1)
for _, keys in ipairs({ "<C-w>v", "<C-w>s", "<CR>" }) do
  select_row(2)
  lead:feed(keys)
  assert(lead:inspect().session == 2, keys .. lead:screen())
  assert(lead:screen():find("Read the parser"), lead:screen())
  assert((lead:screen():find("Deleted task") ~= nil) == (keys ~= "<CR>"), keys .. lead:screen())
  lead:feed("<Esc>gu")
  assert(lead:inspect().session == 1, keys .. lead:screen())
  if keys ~= "<CR>" then lead:lua("naive.windows.close(naive.windows.find({ resource = naive.sessions.list()[2].conversation }).id)") end
end

local chat = naive.headless.new()
chat:open("/work/project")
chat:submit("Review the parser")
chat:feed("<Esc>gag")
assert(chat:screen():find("Wait for the current turn"))
chat:notify("reply", { session = 1, text = "Check unicode 🍊" })
chat:lua([[
  calls, submissions, switches = 0, 0, {}
  naive.state.watch(naive.sessions.state(naive.sessions.list({active=true})[1]), function(current, previous)
    if current.provider ~= previous.provider then
      switches[#switches + 1] = previous.provider .. "/" .. current.provider
    end
  end)
  naive.sessions.before_submit:add(function(event)
    submissions = submissions + 1
    if event.context then
      calls = calls + 1
      captured = event.context
    end
  end)
]])
chat:feed("gagclaude<CR>")
assert(chat:screen():find(" Claude *\n") and not chat:screen():find("Codex → Claude"), chat:screen())
chat:feed("gagcodex<CR>")
eventually(chat, function()
  return chat:lua("=table.concat(switches, ',')") == '"codex/claude,claude/codex"'
end)
assert(chat:lua("=submissions") == "0")
chat:submit("One more check")
assert(not chat:screen():find("Codex → Claude", 1, true), chat:screen())
chat:notify("reply", { session = 1, text = "Parser is ready" })
chat:feed("<Esc>gagclaude<CR>")
assert(chat:lua("=calls") == "0")
chat:submit("Continue")
assert(chat:screen():find("─  Codex → Claude  ─", 1, true), chat:screen())
assert(chat:lua([[
  local session = naive.sessions.list()[1]
  local lines = require("naive.conversation").preview(session, { width = 50, height = 30 })
  for _, line in ipairs(lines) do
    if type(line) == "table" and line[4] and line[4].text == "Claude" then
      return line[4].style
    end
  end
]]) == '"agent.claude"')
assert(chat:lua("=calls") == "1")
assert(chat:lua("=captured"):find("Check unicode 🍊"))
assert(chat:lua("=captured"):find("Parser is ready"))
assert(chat:screen():find("Review the parser") and chat:screen():find("Continue"))
chat:notify("reply", { session = 1, text = "Added parser checks" })
chat:feed("<Esc>gagcodex<CR>")
assert(chat:screen():find(" Codex *\n") and not chat:screen():find("Claude → Codex"), chat:screen())
assert(chat:lua("=calls") == "1")
chat:submit("Review those tests")
assert(chat:screen():find("─  Claude → Codex  ─", 1, true), chat:screen())
assert(chat:lua("=calls") == "2")
local delta = chat:lua("=captured")
assert(delta:find("Added parser checks") and not delta:find("Parser is ready"), delta)
chat:notify("reply", { session = 1, text = "All green" })
chat:submit("One more thing")
assert(chat:lua("=calls") == "2")

chat:notify("reply", { session = 1, text = "Done" })
chat:lua([[
  naive.scope("handoff", { clear = true }):close()
  require("naive.conversation").agent_label:add(function(event)
    event.label = "Selected " .. event.label
  end)
  naive.sessions.before_backend_change:add(function(event)
    event.cancelled = true
  end, { once = true })
  naive.sessions.before_submit:add(function(event)
    assert(not event.context and not event.resume)
    replacement = event.session.provider
    event.context = "Custom project notes"
  end)
]])
chat:feed("<Esc>gagclaude<CR>")
assert(chat:screen():find(" Codex *\n") and not chat:screen():find("Selected Claude"), chat:screen())
chat:feed("gagclaude<CR>")
assert(chat:screen():find("Selected Claude *\n"), chat:screen())
assert(chat:lua("=replacement") == "nil")
chat:submit("With my own plugin")
assert(chat:lua("=replacement") == '"claude"')
assert(chat:lua("=calls") == "2")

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
eventually(sounds, function() return sounds:lua("=#played") == "1" end)
sounds:notify("reply", { session = 1, text = "Done" })
eventually(sounds, function() return sounds:lua("=#played") == "2" end)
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

local lifecycle = naive.headless.new()
lifecycle:lua([[
  seen = {}
  local group = naive.scope("navigation", { clear = true })
  group:on(naive.sessions.events.created, function(event)
    table.insert(seen, "new " .. event.session.project)
  end)
  group:watch(naive.workspace.active_session, function(id)
    table.insert(seen, "enter " .. id)
  end)
]])
lifecycle:open("/work/alpha")
lifecycle:lua('naive.projects.open("/work/beta")')
lifecycle:lua('naive.sessions.focus(1)')
eventually(lifecycle, function() return lifecycle:lua("=#seen") == "5" end)
assert(lifecycle:lua('=table.concat(seen, ",")') == '"new alpha,enter 1,new beta,enter 2,enter 1"')

assert(lifecycle:lua("=#naive.sessions.list()") == "1")
assert(lifecycle:inspect().session == 1)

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
assert(leave_new(project, 'naive.scope("empty_sessions", { clear = true }):close()') == "2")

do
  local app = naive.headless.new({ width = 120, height = 24 })
  app:open("/work/api")
  app:feed("<prefix>%")
  local id = tonumber(app:lua("=naive.terminals.current().id"))
  app:resize(40, 14)
  assert(app:screen():find(">_ 1", 1, true), app:screen())
  app:resize(120, 24)
  app:terminal(id, "first\r\nlast")
  app:feed("<prefix>o")
  assert(app:screen():find("Ctrl%-x kill"), app:screen())
  app:terminal(id, "\rupdated")
  app:lua([[assert(naive.terminals.text(naive.terminals.list()[1].resource, {lines=1}) == "updated")]])
  local preview = app:screen()
  assert(preview:find("updated.*updated"), preview)
  app:feed("<C-x>")
  assert(app:lua("=#naive.terminals.list()") == "0")
  assert(not app:screen():find(">_ 1") and not app:screen():find("Ctrl%-x kill"), app:screen())
end

for _, shortcut in ipairs({ "t", "%" }) do
  local nav = naive.headless.new({ width = 110, height = 26, projects = { "/work/never-opened" } })
  nav:open("/work/alpha")
  nav:feed("<prefix>" .. shortcut)
  assert(nav:inspect().mode == "Terminal", nav:screen())
  local win = nav:inspect().focused
  nav:feed("<prefix>n/work/beta<CR>")
  nav:feed("keep this draft")
  assert(nav:inspect().session == 2, nav:screen())
  nav:feed("<prefix>p")
  assert(nav:screen():find("Switch project") and not nav:screen():find("never%-opened"), nav:screen())
  nav:feed("<C-c><prefix>o")
  assert(nav:screen():find("Terminals") and not nav:screen():find("never%-opened"), nav:screen())
  nav:feed("alpha<CR>")
  local state = nav:inspect()
  assert(state.session == 1 and state.mode == "Terminal" and state.focused == win, nav:screen())
  assert(nav:lua("=#naive.terminals.list()") == "1")
  assert(nav:lua("=naive.tabs.count()") == (shortcut == "t" and "2" or "1"))
  nav:feed("<prefix>pbeta<CR>")
  assert(nav:screen():find("keep this draft"), nav:screen())
  assert(nav:inspect().session == 2, nav:screen())
end

do
  local nav = naive.headless.new({ width = 100, height = 24 })
  nav:open("/work/alpha")
  nav:feed("<Esc>idraft one")
  nav:lua('naive.sessions.create({ cwd = "/trees/feature", project = "/work/alpha" })')
  nav:feed("<Esc>idraft two")
  nav:lua('naive.sessions.focus(1)')
  nav:open("/work/beta")
  nav:feed("<prefix>p")
  assert(nav:screen():find("2/2") and not nav:screen():find("/trees/feature"), nav:screen())
  nav:feed("alpha<CR>")
  assert(nav:inspect().session == 1, nav:screen())
  nav:lua("naive.sessions.focus(2)")
  nav:lua("naive.sessions.focus(3)")
  nav:feed("<Esc>:projects alpha<CR>")
  assert(nav:inspect().session == 2 and nav:inspect().sessions == 3, nav:screen())
end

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
  if size[1] == 48 then questions:feed("<prefix>b") end
  questions:resize(size[1], size[2])
  local text = questions:screen()
  assert(text:find("1/3") and text:find("report?", 1, true) and text:find("CSV +JSON +PDF +Markdown"), text)
  assert(not text:find("Easy to edit") and not text:find("<leader>r"), text)
end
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
questions:click(31, 9)
assert(questions:screen():find("Question 2 of 3") and questions:screen():find("Type your answer…"), questions:screen())
questions:feed("<CR>")
assert(questions:screen():find("Question 2 of 3"))
questions:type("Equipo de diseño")
questions:feed("<S-Tab>")
questions:feed("<prefix>b")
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

local approvals = full_width({ width = 48, height = 15 })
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
approvals:lua("naive.g.hide_sidebar = false")
approvals:resize(96, 24)
approvals:feed("<leader>r")
local command = approvals:screen()
assert(command:find("**literal**", 1, true) and command:find("[file](path)", 1, true), command)
assert(command:find("printf 'done'") and command:find("Approve for this session"))
approvals:feed("2<CR>")
assert(approvals:lua('=decision == "cmd/approve_session"') == "true")

permission("first", "Check settings", { { id = "approve", label = "Approve" }, decline })
permission("second", "Unsupported form", { decline })
approvals:feed("<leader>r")
assert(approvals:screen():find("2/2"), approvals:screen())
approvals:feed("<Down><CR>")
assert(approvals:screen():find("Unsupported form") and not approvals:screen():find("2  Decline"))
approvals:feed("1<CR>")
assert(approvals:lua('=decision == "second/decline"') == "true")
approvals:feed("gay")
assert(approvals:lua('=decision == "first/approve"') == "true")

local split = naive.headless.new({ width = 100, height = 24 })
split:open("/work/chat")
split:submit("Inspect")
split:notify("approval", { session = 1, text = "Run tests?" })
split:lua('naive.sessions.set_draft(1, "keep this draft")')
split:feed("<prefix>%")
local chat = pane(split, "Transcript").bounds
local shell = pane(split, "Terminal").bounds
assert(shell[1] == chat[1] + chat[3] + 1 and shell[4] == 23)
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

do
  local app = full_width({ width = 70, height = 30 })
  app:open("/work/chat")
  app:feed("<Esc>:resize<CR>")
  assert(app:screen():find("No visible split"), app:screen())
  app:feed("<prefix>%")
  local shell = pane(app, "Terminal")
  app:feed("<prefix>wr<C-h><C-h>")
  assert(app:screen():find("Resize"), app:screen())
  app:feed("<Esc>")
  assert(pane(app, "Terminal").bounds[3] == shell.bounds[3] + 10)
  assert(app:inspect().mode == "Terminal" and app:inspect().focused == shell.id)
  app:feed("<C-h>")
  assert(app:inspect().focused == pane(app, "Transcript").id)
  app:feed("<C-w>rl<CR>")
  assert(pane(app, "Terminal").bounds[3] == shell.bounds[3])
  app:feed("idraft<prefix>wr<Right><Esc>!")
  assert(app:lua("=naive.sessions.draft(1)") == '"draft!"')
  assert(pane(app, "Terminal").bounds[3] == shell.bounds[3] - 10)
end

do
  local app = naive.headless.new({ width = 36, height = 24 })
  app:open("/work/chat")
  app:feed('<prefix>"')
  local height = pane(app, "Terminal").bounds[4]
  app:feed("<prefix>wr<C-k><Esc>")
  assert(pane(app, "Terminal").bounds[4] == height + 5)
  app:feed("<prefix>wrjjjj<Esc>")
  assert(pane(app, "Terminal").bounds[4] == 4)
end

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

local mapped = naive.headless.new({ width = 100, height = 24 })
mapped:open("/work/chat")
mapped:lua([[
  naive.keymap.del("t", "<C-h>")
  naive.keymap.set("t", "<C-b>", function()
    naive.keymap.set("t", "<C-b>", function() naive.panels.focus("left") end)
    called = true
  end)
]])
mapped:feed("<prefix>%<C-b>")
assert(mapped:lua("=called") == "true" and mapped:inspect().mode == "Terminal")
mapped:feed("<C-b>")
assert(mapped:inspect().focused == pane(mapped, "Transcript").id)
mapped:feed("<C-h>")
assert(mapped:inspect().focused == pane(mapped, "Sessions").id)

local expr = naive.headless.new({ width = 100, height = 24 })
expr:open("/work/chat")
expr:lua([[
  assert(naive.terminals.current() == nil)
  naive.commands.add("expr_hello", function() naive.notify("from cmd") end)
  naive.keymap.set("t", "<C-h>", function()
    local term = naive.terminals.current()
    seen = term.process .. " " .. term.resource.uri
    if term.process ~= "nvim" then return function() naive.panels.focus("left") end end
  end, { expr = true })
  naive.keymap.set("t", "<C-g>", function()
    return function() naive.notify("chosen") end
  end, { expr = true })
  naive.keymap.set("t", "<C-y>", function()
    return "<Cmd>expr_hello<CR>"
  end, { expr = true })
  naive.terminals.open({ command = { "/usr/bin/nvim", "." }, split = "right" })
]])
local editor = expr:inspect().focused
assert(expr:inspect().mode == "Terminal")
expr:feed("<C-h>")
assert(expr:lua("=seen"):find("nvim terminal://", 1, true), expr:lua("=seen"))
assert(expr:inspect().focused == editor and expr:inspect().mode == "Normal")
assert(expr:lua("=naive.terminals.current().process") == '"nvim"')
expr:lua('naive.terminals.open({ split = "right", fresh = true })')
expr:feed("<C-h>")
assert(expr:lua("=seen"):find("sh terminal://", 1, true), expr:lua("=seen"))
assert(expr:inspect().focused == editor)
expr:feed("<C-g>")
assert(expr:screen():find("chosen"), expr:screen())
expr:feed("<C-y>")
assert(expr:screen():find("from cmd"), expr:screen())
local move = naive.headless.new({ width = 100, height = 24 })
move:open("/work/chat")
move:submit("Inspect")
move:feed("<prefix>%")
local transcript, program = pane(move, "Transcript").id, pane(move, "Terminal").id
assert(move:inspect().focused == program)
assert(move:lua('=naive.panels.neighbor("left")') == "true")
assert(move:lua('=naive.panels.neighbor("right")') == "false")
assert(move:lua('=naive.panels.focus("right")') == "false")
assert(move:inspect().focused == program)
assert(move:lua('=naive.panels.focus("left")') == "true")
assert(move:inspect().focused == transcript and move:inspect().mode == "Normal")
move:lua('naive.panels.focus("down")')
assert(move:inspect().focused == pane(move, "Prompt").id)
move:lua('naive.panels.focus("up"); naive.panels.neighbor("up")')
move:lua('naive.panels.focus("left")')
assert(move:inspect().focused == pane(move, "Sessions").id)
move:lua('naive.panels.focus("right")')
move:feed(":")
move:type('lua if naive.panels.focus("right") then naive.windows.zoom() end')
move:feed("<CR>")
assert(move:inspect().focused == program and move:inspect().mode == "Terminal")
assert(not pane(move, "Transcript"), move:screen())
move:feed("<prefix>wz")
move:lua([[
  naive.keymap.set("t", "<C-g>", function()
    if naive.panels.neighbor("left") then return function() naive.panels.focus("left") end end
  end, { expr = true })
]])
move:feed("<C-g>")
assert(move:inspect().focused == transcript)
local ok, err = pcall(move.lua, move, 'naive.panels.focus("north")')
assert(not ok and tostring(err):find("expected left, down, up or right", 1, true), tostring(err))

for body, message in pairs({
  ['return "panels.left"'] = "expected <Cmd>command<CR> or a function",
  ['return "missing.command"'] = "expected <Cmd>command<CR> or a function",
  ['return "<Cmd>missing.command<CR>"'] = "Unknown command: missing.command",
  ["return 42"] = "to return an action or nil, got integer",
  ["naive.windows.close()"] = "from an action callback",
}) do
  local broken = naive.headless.new({ width = 100, height = 24 })
  broken:open("/work/chat")
  broken:lua(('naive.keymap.set("t", "<C-e>", function() %s end, { expr = true })'):format(body))
  broken:feed("<prefix>%")
  local ok, err = pcall(broken.feed, broken, "<C-e>")
  assert(not ok and tostring(err):find(message, 1, true), tostring(err))
end

do
  local app = naive.headless.new({ width = 120, height = 24 })
  app:lua([[
    local conversation = require("naive.components.conversation")
    conversation:before("transcript", "composer")
    conversation:after("composer", "project", function(ctx)
      assert(ctx.width == ctx.window.width)
      if ctx.owns_draft then return naive.ui.text("Draft project", { height = 1 }) end
    end)
  ]])
  app:open("/work/demo")
  app:submit("Inspect changes")
  app:notify("approval", { session = 1, text = "Run tests?" })
  eventually(app, function() return app:screen():find("Run tests?", 1, true) end)
  app:feed("<Esc>iKeep this<Esc><C-w>v")
  local function check(right)
    local prompt = pane(app, "Prompt")
    assert((prompt.bounds[1] >= 75) == right and prompt.bounds[2] == 0, app:screen())
    local screen = app:screen()
    for _, text in ipairs({ "Keep this", "Draft project", "Run tests?" }) do
      local _, last = screen:find(text, 1, true)
      assert(last and not screen:find(text, last + 1, true), screen)
    end
    return prompt.id
  end
  local id = check(true)
  app:feed("<C-h>")
  assert(check(false) == id)
end

local views = full_width({ width = 60, height = 18 })
views:open("/work/chat")
views:submit("Inspect")
views:notify("reply", { session = 1, text = "Hello" })
views:feed("<Esc><C-w>v")
local right = pane(views, "Prompt")
assert(right.bounds[1] == 30 and right.bounds[3] == 30)
views:feed("<C-h>")
local left = pane(views, "Prompt")
assert(left.id == right.id and left.bounds[1] == 0 and left.bounds[3] == 29)

views:feed("<C-w>s")
assert(views:screen():find("─┤"), views:screen())

do
  local app = full_width({ width = 60, height = 18 })
  app:open("/work/chat")
  app:feed("<prefix>%")
  local shell = pane(app, "Terminal")
  app:feed("<C-a>h<C-h>")
  assert(pane(app, "Terminal").bounds[3] == 35, app:screen())
  assert(app:inspect().focused == pane(app, "Transcript").id)
  app:feed("<C-a>h<C-l>")
  assert(app:inspect().focused == shell.id)
  assert(pane(app, "Terminal").bounds[3] == 40)
end

local function dividers(app)
  local names, colors = {}, {}
  names[app:lua('=naive.ui.highlight.get("window.separator.active").fg'):match("#%x+")] = "active"
  names[app:lua('=naive.ui.highlight.get("window.separator").fg'):match("#%x+")] = "idle"
  for x, y, symbol, fg in app:cells() do
    if symbol == "│" or symbol == "─" then colors[x .. "," .. y] = names[fg] or fg end
  end
  return colors
end
do
  local app = full_width({ width = 60, height = 18 })
  app:open("/work/chat")
  app:feed("<prefix>%")
  local shell = pane(app, "Terminal")
  local colors = dividers(app)
  for y = 0, 16 do assert(colors["29," .. y] == "idle", app:screen()) end
  app:feed("<prefix>hh")
  assert(pane(app, "Terminal").bounds[3] == 40)
  app:feed("l")
  assert(pane(app, "Terminal").bounds[3] == 30)
  app:drag(29, 4, 24, 8)
  assert(pane(app, "Terminal").bounds[3] == 35, app:screen())
  assert(app:inspect().focused == shell.id and app:inspect().mode == "Terminal")
  app:feed("<C-h>")
  colors = dividers(app)
  for y = 0, 16 do assert(colors["24," .. y] == "idle", app:screen()) end
  app:feed("i<prefix><C-h>hxhj")
  assert(pane(app, "Terminal").bounds[3] == 45)
  assert(app:lua("=naive.sessions.draft(1)") == '"xhj"')
end

do
  local app = full_width({ width = 60, height = 18 })
  app:open("/work/chat")
  app:feed('<prefix>"')
  local colors = dividers(app)
  for x = 0, 59 do assert(colors[x .. ",8"] == "idle", app:screen()) end
  app:drag(9, 8, 8, 0)
  assert(pane(app, "Terminal").bounds[4] == 12)
  app:feed("<C-k>")
  colors = dividers(app)
  for x = 0, 59 do assert(colors[x .. ",4"] == "idle", app:screen()) end
end

local focus, marks = pane(views, "Prompt").bounds, dividers(views)
local edge = focus[1] + focus[3]
assert(marks[edge .. "," .. focus[2]] == "active", views:screen())
assert(marks["0,8"] == "active" and marks[edge .. ",0"] == "idle", views:screen())
views:feed("<C-l><C-w>s")
assert(views:screen():find("─┼─"), views:screen())
views:feed("<C-w>z")
assert(not views:screen():find("┼"), views:screen())
views:resize(24, 18)
views:feed("<C-w>z")
assert(not views:screen():find("│"), views:screen())
views:resize(25, 18)
assert(views:screen():find("─┼─"), views:screen())

local custom = full_width({ width = 60, height = 20 })
custom:open("/work/tool")
custom:lua([[
  local ui = naive.ui
  ui.window_separators = function(rects)
    assert(#rects == 1 and rects[1].width == 1)
    local lines = {}
    for i = 1, rects[1].height do lines[i] = "|" end
    return { lines }
  end
  require("naive.defaults").setup {
    transcript = function(ctx)
      return naive.tabs.render(ctx, function(win, visible)
        if win.resource == ctx.session.conversation then return win:view() end
        local label = ("%dx%d / %d"):format(win.width, win.height, #visible)
        if win.focused then label = "Active " .. label end
        return ui.column { ui.text({ label }, { height = 1 }), win:view() }
      end)
    end,
  }
]])
custom:feed("<prefix>%")
assert(custom:screen():find("|Active 30x19 / 2"), custom:screen())
assert(not pane(custom, "Prompt") and pane(custom, "Terminal").bounds[2] == 1)
custom:feed("<prefix>wz")
assert(custom:screen():find("Active 60x19 / 1"), custom:screen())

local alerts = naive.headless.new({ width = 80, height = 20 })
alerts:open("/work/alpha")
alerts:submit("Review")
alerts:notify("reply", { session = 1, text = "Ready" })
eventually(alerts, function() return alerts:screen():find("✓ Agent finished", 1, true) end)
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

local floats = naive.headless.new({ width = 80, height = 24 })
floats:open("/work/pickers")
floats:feed("<Esc><prefix>s")
assert(floats:inspect().dialog)
floats:lua('naive.notify("Build finished", { duration = 100 })')
floats:wait(150)
assert(not floats:screen():find("Build finished"))
floats:feed("<Esc><Esc>")
assert(floats:screen():find("Build finished"), floats:screen())
floats:wait(150)
assert(not floats:screen():find("Build finished"))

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

floats:lua([[
  naive.ui.float { render = function()
    return { width = 20, height = 1, view = naive.ui.text("Close me") }
  end }
]])
assert(floats:screen():find("Close me"), floats:screen())
floats:feed("<C-c>")
assert(not floats:screen():find("Close me"))

floats:lua([[
  local ui = naive.ui
  unpin = ui.float {
    focusable = false, anchor = "top-right", x = 1, width = 12, height = 1,
    view = ui.text("Pinned hint"),
  }
]])
floats:feed("<leader>")
floats:wait(350)
assert(floats:screen():find("Pinned hint") and floats:screen():find("Switch session or project", 1, true), floats:screen())
floats:feed("<Esc><C-w>")
floats:wait(350)
assert(floats:screen():find("Ctrl-w · Windows", 1, true) and floats:screen():find("Split right", 1, true), floats:screen())
floats:resize(54, 10)
assert(floats:screen():find("Pinned hint"))
floats:feed("<Esc>")
floats:lua("unpin()")
assert(not floats:screen():find("Pinned hint"))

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
mentions:lua([[
  local options = naive.sessions.options
  naive.sessions.options = function(agent, ...)
    if agent == "opencode" then
      return { { id = "model", choices = { { id = "vendor/opus:latest", label = "Opus" } } } }
    end
    return options(agent, ...)
  end
]])
mentions:type("using @opus:open")
mentions:feed("<Tab>")
check_mention()
assert(mentions:screen():find("using @Opus", 1, true), mentions:screen())
assert(not mentions:screen():find("model:", 1, true), mentions:screen())
mentions:feed("<CR>")
mentions:lua([[
  local source, caller = table.unpack(naive.sessions.list())
  assert(naive.sessions.turns(caller.id)[1].prompt == "Compare src/main.lua with @[Review the picker](session:" .. source.uuid .. ") using @[Opus](model:opencode:vendor/opus:latest) ")
  local result = naive.tools.call(caller, nil, "read_session", { session_id = source.uuid, all_projects = true })
  assert(result.turns[1].text == "User: Review the picker\nAssistant: Looks good", result.turns[1].text)
]])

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
    if argv[1] == "git" and argv[2] == "config" then
      return done({ code = 0, stdout = "remote.origin.url git@github.com:demo/app.git" })
    end
    if argv[1] ~= "gh" then return system(argv, opts, done) end
    assert(argv[2] == "auth")
    done({ code = 0, stdout = "test-token" })
  end
  naive.net.request = function(url, opts, done)
    assert(url == "https://api.github.com/graphql" and opts.headers.Authorization == "Bearer test-token")
    local items = { nodes = { { number = 2, title = "Add tabs", url = "https://github.com/demo/app/pull/2" } } }
    done({ status = 200, body = naive.json.encode({ data = { repository = { items = items } } }) })
  end
]])
tasks:feed("<Esc>i")
tasks:type("/spa")
tasks:feed("<Tab>")
assert(tasks:screen():find("1/4", 1, true) and tasks:screen():find("/spawn antigravity", 1, true), tasks:screen())
tasks:feed("<C-n>")
tasks:feed("<C-n>")
assert(tasks:screen():find("3/4", 1, true) and tasks:screen():find("/spawn codex", 1, true), tasks:screen())
tasks:feed("<C-p>")
assert(tasks:screen():find("2/4", 1, true) and tasks:screen():find("/spawn claude", 1, true), tasks:screen())
tasks:feed("<Tab>")
tasks:type("Review with @co")
assert(tasks:screen():find("1/1", 1, true) and tasks:screen():find("@codex", 1, true), tasks:screen())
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

tasks:feed("<Esc>i")
tasks:type("Keep this draft")
tasks:feed("<Esc>:spawn codex Check tests<CR>")
tasks:lua([[
  local parent, _, child = table.unpack(naive.sessions.list())
  assert(naive.sessions.draft(parent.id) == "Keep this draft")
  assert(child.parent == parent.id and naive.sessions.turns(child.id)[1].prompt == "Check tests")
]])

do
  local app = naive.headless.new({ width = 130, height = 30 })
  app:open("/work/project")
  app:submit("Delegate")
  app:lua([[
    naive.sessions.create({ parent = 1, background = true, prompt = "Work", title = "Subtask",
      links = { ["naive:subagent"] = "spawn", ["naive:report"] = "pending" } })
  ]])
  app:notify("reply", { session = 1, text = "Waiting" })
  local waiting = app:screen()
  assert(waiting:find("Working  1") and waiting:find("◷ Delegate", 1, true), waiting)
  assert(waiting:find("Waiting for Subtask") and not waiting:find("Agent finished") and not waiting:find("✓ Done"), waiting)
  app:notify("reply", { session = 2, text = "**Result**" })
  eventually(app, function() return app:lua("=naive.sessions.list()[1].busy") == "true" end)
  app:notify("reply", { session = 1, text = "Merged" })
  local screen = app:screen()
  assert(not screen:find("Waiting for Subtask"), screen)
  assert(not screen:find("Agent finished · Subtask", 1, true), screen)
  assert(not screen:find("↳", 1, true) and not screen:find("session_id", 1, true), screen)
  assert(screen:find("▸ ✓ Subtask  Codex · completed", 1, true) and not screen:find("Result", 1, true), screen)
  app:feed("<Esc><C-k>ggjjza")
  assert(app:screen():find("Result", 1, true) and not app:screen():find("**", 1, true), app:screen())
  app:feed("<CR>")
  assert(app:inspect().session == 2 and app:screen():find("↳", 1, true), app:screen())
end

do
  local app = naive.headless.new({ width = 130, height = 30 })
  app:open("/work/project")
  app:submit("Delegate")
  for i = 1, 3 do
    app:lua(([[
      naive.sessions.create({ parent = 1, background = true, prompt = "Work", title = "Subtask %d",
        links = { ["naive:subagent"] = "spawn" } })
    ]]):format(i))
  end
  app:notify("reply", { session = 1, text = "Waiting" })
  app:lua([[
    local tasks = {}
    for i = 1, 2 do
      tasks[i] = { title = "Subtask " .. i, agent = "codex", session = naive.sessions.list()[i + 1].uuid,
        status = "completed", text = "Finding " .. i }
    end
    local prompt = require("naive.reports").results(tasks)
    naive.sessions.follow_up(1, prompt.text, { origin = prompt.origin })
  ]])
  app:notify("reply", { session = 1, text = "Merged" })
  app:feed("<Esc><C-k>ggjjjza")
  local screen = app:screen()
  assert(screen:find("▸ ✓ Subtask 1", 1, true) and screen:find("▾ ✓ Subtask 2", 1, true), screen)
  assert(screen:find("╰ Finding 2", 1, true) and not screen:find("Finding 1", 1, true), screen)
  app:feed("j<CR>")
  assert(app:inspect().session == 3, app:screen())
end

tasks:lua([[
  local keys = require("naive.subagents").keys
  keys.right, keys.below = "<C-y>", nil
]])
tasks:feed("gas")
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
  app:feed("<Esc>gas")
  return app
end

do
  local app = agent_picker(120, 24)
  assert(app:screen():find("Trace expiry") and app:screen():find("Check tests"))
  app:feed("expiry<CR>")
  eventually(app, function() return app:inspect().session == 2 end)
  assert(app:screen():find("Subagent") and app:inspect().session == 2, app:screen())
  assert(not app:screen():find("Subagent ·", 1, true), app:screen())
  app:feed("i")
  app:type("Keep my draft")
  app:feed("<prefix>ab")
  assert(app:inspect().session == 1)
  app:feed("<C-k>ggj<C-w>v")
  assert(app:screen():find("Keep my draft") and app:screen():find("Review token rotation"), app:screen())
  assert(app:inspect().sessions == 2)
  app:feed("<C-h>")
  assert(app:inspect().session == 1)
  app:feed("<C-l>")
  assert(app:inspect().session == 2)
  app:feed("<C-w>c")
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

do
  local app = agent_picker(120, 24)
  app:feed("expiry<CR>")
  eventually(app, function() return app:inspect().session == 2 end)
  app:notify("reply", { session = 2, text = "Saved reply" })
  app:feed("gu")
  app:lua("naive.sessions.focus(2)")
  assert(app:screen():find("Saved reply") and app:lua("=naive.sessions.list()[2].busy") == "false")
  app:feed("gugasexpiry<CR>")
  assert(app:inspect().sessions == 2 and app:inspect().session == 2, app:screen())
  eventually(app, function() return app:lua("=naive.sessions.list()[2].busy") == "true" end)
  app:notify("reply", { session = 2, text = "Resumed reply" })
  assert(app:screen():find("Resumed reply"), app:screen())
end

for _, step in ipairs({
  { "check tests<C-v>", 1 }, { "<Esc>j<C-s>", 2 },
  { "<C-n><C-s>", 2 }, { "tests<Esc><C-v>", 1 },
}) do
  local app = agent_picker(130, 30)
  app:feed(step[1])
  eventually(app, function() return app:inspect().session == 2 end)
  local state, axis = app:inspect(), step[2]
  assert(state.session == 2 and state.dialog == naive.json.null and app:screen():find("› Check tests"), app:screen())
  local parent, child, composer, main
  for _, win in ipairs(state.windows) do
    if win.resource ~= naive.json.null and win.resource.kind == "draft" then
      if win.resource.session == 1 then main = win else composer = win end
    end
    if win.resource ~= naive.json.null and win.resource.kind == "conversation" then
      if win.resource.session == 1 then parent = win end
      if win.resource.session == 2 then child = win end
    end
  end
  assert(not app:screen():find(" · live", 1, true), app:screen())
  assert(child.bounds[axis] >= parent.bounds[axis] + parent.bounds[axis + 2], app:screen())
  assert(child.id == state.focused and composer.resource.session == 2)
  local footer = 2
  assert(main.bounds[1] == parent.bounds[1])
  assert(main.bounds[2] == parent.bounds[2] + parent.bounds[4] + footer, app:screen())
  assert(composer.bounds[2] + composer.bounds[4] == state.size[2] - 1, app:screen())
  assert(not app:screen():find("Subagent ·", 1, true), app:screen())
end

do
  local app = agent_picker(130, 25)
  local function status()
    return app:screen():match("([^\n]+)\n?$")
  end
  app:feed("tests<C-v>")
  eventually(app, function() return app:inspect().session == 2 end)
  app:notify("reply", { session = 2, text = "Tests passed" })
  assert(status():find("Done") and status():find("1 running"), app:screen())
  app:feed("<C-h>")
  assert(status():find("Working") and not status():find("1 running"), app:screen())
  app:feed("<C-l>")
  assert(status():find("Done") and not status():find("Codex") and app:screen():find("Codex"), app:screen())
end

do
  local app = agent_picker(150, 26)
  app:lua("w = naive.windows; original = w.current()")
  app:feed("tests<CR>")
  eventually(app, function() return app:inspect().session == 2 end)
  app:lua([[
    local win = w.current()
    assert(win.id == original.id and win.group == original.group)
    assert(win.resource.session == 2 and #w.list() == 1)
  ]])
  app:feed("gu")
  app:lua("assert(w.current().id == original.id and w.current().resource == original.resource)")
  app:feed("gastests<C-t>")
  eventually(app, function() return app:inspect().session == 2 end)
  assert(app:screen():find("2: Check tests", 1, true), app:screen())
  app:lua([[
    child = w.current()
    assert(child.group ~= original.group and not w.get(original.id).visible)
    assert(naive.tabs.count() == 2)
  ]])
  app:feed("gu")
  app:lua("assert(w.current().id == original.id and w.session() == 1); naive.tabs.next()")
  app:lua("assert(w.current().id == child.id and w.session() == 2); w.close()")
  app:lua("assert(w.current().id == original.id and not w.get(child.id))")
end

for _, key in ipairs({ "<CR>", "<C-v>", "<C-t>" }) do
  local app = agent_picker(150, 26)
  app:lua("w = naive.windows; original = w.current()")
  app:feed("tests" .. key)
  eventually(app, function() return app:inspect().session == 2 end)
  app:lua("naive.sessions.focus(1)")
  app:lua("assert(w.session() == 1 and w.current().id == original.id and w.current().resource == original.resource)")
end

do
  local app = agent_picker(210, 32)
  app:feed("tests<C-v>")
  eventually(app, function() return app:inspect().session == 2 end)
  app:notify("approval", { session = 1, text = "Parent request" })
  app:notify("approval", { session = 2, text = "Child request" })
  local y = 0
  for line in app:screen():gmatch("([^\n]*)\n") do
    local x = line:find("Decline", 1, true)
    if x then app:click(x, y) break end
    y = y + 1
  end
  eventually(app, function() return not app:screen():find("Parent request") end)
  assert(app:screen():find("Child request") and app:inspect().session == 2)
  app:lua("naive.terminals.open({ tab = true, fresh = true })")
  assert(app:lua("=naive.tabs.is_terminal()") == "true")
  app:input({ Key = { code = { F = 12 }, modifiers = "", kind = "Press", state = "" } })
  assert(app:lua("=naive.tabs.current()") == "1" and app:inspect().session == 2)
  app:feed("<C-h>")
  app:lua([[
    reads = 0
    require("naive.review.api").read = function(_, done)
      reads = reads + 1
      done(nil, "Simulated error")
    end
    require("naive.review").open("https://github.com/example/repo/pull/12")
  ]])
  eventually(app, function() return app:lua("=reads") == "1" end)
  app:lua("pr = naive.windows.current(); assert(pr.resource.session == 1)")
  app:feed("<C-l>")
  app:lua([[
    assert(naive.windows.session() == 2)
    local other = naive.resources.get_or_create { uri = pr.uri }
    assert(other.session == 2 and other ~= pr.resource)
  ]])
  app:feed("<C-h>R")
  app:lua("assert(naive.windows.current().id == pr.id and reads == 2 and naive.windows.session() == 1)")
  app:feed("q")
  app:lua("assert(not naive.windows.get(pr.id))")
end

do
  local app = naive.headless.new { width = 140, height = 30 }
  app:open("/work/restart")
  app:lua([[
    local session = naive.sessions.list({active=true})[1]
    local function leaf(key)
      return { kind = "window", key = key, resource = session.conversation }
    end
    local tree = require("naive.panes").new("workspace:9", {
      kind = "tabs", name = "session", key = "workspace:9:tabs", history = 2,
      children = {
        { kind = "split", key = "workspace:9:1", zoom = "tab:1", size = 0.4,
          children = { leaf("tab:1"), leaf("workspace:9:2") } },
        { kind = "overlay", key = "workspace:9:3", return_zoom = "tab:2",
          children = { leaf("tab:2"), leaf("workspace:9:4") } },
      },
    })
    tree.zoomed, tree.home = "tab:1", "tab:2"
    local original = naive.tabs.tree()
    naive.tabs.restore(session.id, tree)
    saved_original = original
  ]])
  local data = assert(app:pack_restart())
  app:lua([[
    local session = naive.sessions.list({active=true})[1]
    naive.tabs.restore(session.id, saved_original)
  ]])
  app:unpack_restart(data)
  app:wait(60)
  app:lua([[
    local tree = naive.tabs.tree()
    local pair, overlay = table.unpack(tree.root.children)
    local first, second = pair.children[1].key, overlay.children[1].key
    assert(first ~= second and first:match("^workspace:1:%d+$") and second:match("^workspace:1:%d+$"))
    assert(tree.zoomed == first and pair.zoom == first and naive.windows.current().group == first)
    assert(tree.home == second and overlay.return_zoom == second)
    assert(pair.key == "workspace:1:1" and pair.size == 0.4 and tree.root.history == 2)
  ]])
end

do
  local app = naive.headless.new({ width = 165, height = 24 })
  app:open("/work/first")
  app:open("/work/second")
  app:feed("<Esc>")
  app:lua([[
    w = naive.windows
    local a, b = table.unpack(naive.sessions.list())
    left, first = w.current(), a.conversation
    w.open(first, { split = "right" })
  ]])
  app:lua("right = w.current(); w.set_resource(left.id, first)")
  app:lua([[
    assert(w.current().id == right.id and w.get(left.id).resource == first)
    local tree = naive.tabs.tree()
    assert(w.get(left.id).group ~= right.group and w.session() == 1)
    assert(tree:parent(left.group).kind == "split" and tree:parent(left.group) == tree:parent(right.group))
    w.set_resource(left.id, left.resource)
  ]])
  app:lua("assert(w.current().id == right.id and w.get(left.id).resource == left.resource)")
end

do
  local app = agent_picker(144, 28)
  app:feed("tests<C-v>")
  eventually(app, function() return app:inspect().session == 2 end)
  app:feed("i")
  app:type("Child follow-up")
  app:feed("<Esc><C-h>i")
  app:type("Parent follow-up")
  app:feed("<Esc>")
  assert(app:inspect().session == 1 and app:screen():find("Child follow-up", 1, true), app:screen())
  app:lua([[
    local a, b = table.unpack(naive.sessions.list())
    assert(naive.resources.visible(a.draft_resource) and naive.resources.visible(b.draft_resource))
    assert(naive.sessions.draft(a.id) == "Parent follow-up" and naive.sessions.draft(b.id) == "Child follow-up")
    local left, right = table.unpack(naive.windows.list())
    local tree = naive.tabs.tree()
    assert(left.group ~= right.group and #naive.windows.list() == 2)
    assert(tree:parent(left.group).kind == "split" and tree:parent(left.group) == tree:parent(right.group))
  ]])
  app:notify("reply", { session = 2, text = "Child finished" })
  app:notify("reply", { session = 1, text = "Parent finished" })
  app:feed("<C-l>a<CR>")
  app:lua([[
    assert(naive.windows.session() == 2 and naive.windows.current().resource == naive.sessions.list()[2].conversation)
    assert(naive.sessions.turns(2)[2].prompt == "Child follow-up")
    assert(naive.sessions.draft(1) == "Parent follow-up" and naive.sessions.draft(2) == "")
  ]])
  app:feed("<Esc><C-h>a<CR>")
  app:lua('assert(naive.sessions.turns(1)[2].prompt == "Parent follow-up")')
  app:feed("<Esc>gastests<C-v>")
  assert(app:inspect().session == 2 and app:lua("=#naive.windows.list()") == "2", app:screen())
  app:resize(46, 14)
  assert(app:screen():find("Subagent") and not app:screen():find("Parent finished"), app:screen())
  app:feed("gu")
  assert(app:inspect().session == 1 and not app:screen():find("Subagent"), app:screen())
  app:resize(144, 28)
  app:feed("<C-l><C-w>c")
  assert(app:inspect().session == 1 and app:lua("=#naive.windows.list()") == "1", app:screen())
  app:notify("reply", { session = 2, text = "Child completed in background" })
  app:lua('assert(not naive.sessions.list()[2].busy)')
end

do
  local app = naive.headless.new({ width = 126, height = 24 })
  app:open("/work/other")
  app:open("/work/home")
  app:feed("<Esc>")
  app:lua('naive.windows.open(naive.sessions.list()[1].conversation, { tab = true })')
  local function check(id)
    local state = app:inspect()
    assert(state.session == id, app:screen())
    local count = 0
    for _, win in ipairs(state.windows) do
      if win.resource ~= naive.json.null and win.resource.kind == "draft" then
        assert(win.resource.session == id, app:screen())
        count = count + 1
      end
    end
    assert(count == 1 and app:lua("=naive.windows.session()") == tostring(id), app:screen())
  end
  check(1)
  app:lua("naive.tabs.previous()")
  check(2)
  app:lua("naive.tabs.next()")
  check(1)
  app:lua("naive.windows.close()")
  check(2)
end

do
  local app = naive.headless.new({ width = 192, height = 34 })
  for _, name in ipairs({ "first", "second", "host" }) do
    app:open("/work/" .. name)
    app:feed("<Esc>i")
    app:type("Draft for " .. name)
  end
  app:feed("<Esc>")
  app:lua([[
    local first, second = table.unpack(naive.sessions.list())
    a, b, second_draft = first.conversation, second.conversation, second.draft_resource
    naive.windows.open(a, { split = "right" })
  ]])
  app:lua('naive.windows.open(b, { split = "down" })')
  app:lua([[
    local visible = 0
    for _, win in ipairs(naive.windows.list()) do if win.visible then visible = visible + 1 end end
    assert(visible == 3 and naive.windows.session() == 2)
    naive.windows.open(a, { reuse = true })
  ]])
  assert(app:inspect().session == 1 and app:lua("=naive.resources.visible(second_draft)") == "true", app:screen())
  app:feed("<C-w>z")
  assert(app:lua("=naive.resources.visible(second_draft)") == "false", app:screen())
  app:feed("<C-w>z")
  assert(app:lua("=naive.resources.visible(second_draft)") == "true", app:screen())
  app:lua('naive.windows.close(naive.windows.find { resource = b }.id)')
  app:lua('assert(not naive.windows.find { resource = b, visible = true } and naive.sessions.draft(2) == "Draft for second")')
end

do
  local app = agent_picker(130, 30)
  app:feed("zzz<C-v>")
  assert(app:inspect().dialog == "zzz" and app:inspect().sessions == 1)
end
local review = full_width({ width = 116, height = 24 })
review:lua([[
  naive.scope("notifications", { clear = true }):close()
  naive.buffers.after_setup(function(buffer)
    naive.keymap.set("n", "X", function(ctx)
      at, byte = ctx.cursor.item, ctx.cursor.byte
    end, { buffer = buffer })
  end)
  naive.g.sounds = false
  naive.g.statusline_git = false
]])
review:open("/work/project")
review:submit("Review")
review:notify("reply", { session = 1, text = "Ready [PR #12](https://github.com/example/repo/pull/12)" })
eventually(review, function() return review:screen():find("PR #12", 1, true) end)
review:lua([[
  -- Keep notices from obscuring the tabs in the small test window.
  naive.notify = function(text) notice = text end
  local defer = naive.defer
  naive.defer = function(ms, fn, keep)
    if ms == 20000 then poll = fn else defer(ms, fn, keep) end
  end
  pr = {
    title = "Preview changes", headRefOid = string.rep("a", 40), baseRefOid = "b",
    author = { login = "alice" }, baseRefName = "main", headRefName = "feature", state = "OPEN",
    additions = 1, deletions = 1, changedFiles = 1, reviewDecision = "APPROVED",
    body = "<!-- template -->Ready for **review**<br><details><summary>Tests</summary>\n\n- [x] Build\n</details>",
    bodyHTML = '<p>Ready for <strong>review</strong></p><details><summary>Tests</summary>'
      .. '<ul><li><input type="checkbox" disabled="" checked=""> Build</li></ul></details>',
    comments = { { author = { login = "bob" }, body = "Looks <b>good</b>!", bodyHTML = "<p>Looks <b>good</b>!</p>" } },
    statusCheckRollup = { { name = "Build", conclusion = "SUCCESS" } },
  }
  local asset = "https://github.com/user-attachments/assets/1234-5678"
  local signed = "https://private-user-images.githubusercontent.com/123/demo.png?jwt=example"
  local screenshot = '<p><img src="' .. asset .. '" alt="Preview image"></p>'
  pr.bodyHTML = pr.bodyHTML .. screenshot .. '<img src="https://example.org/logo.png" alt="Logo">'
  pr.comments[1].bodyHTML = pr.comments[1].bodyHTML .. screenshot
  downloads, lookups = 0, 0
  reads, files, merges, approvals, posts, replies, stacks = 0, 0, 0, 0, 0, 0, 0
  local function image(url, opts, done)
    assert(not opts.headers)
    assert(opts.redirect == false)
    if opts.method == "HEAD" then
      assert(url == asset)
      lookups = lookups + 1
      return done({ status = 302, headers = { location = signed }, body = "" })
    end
    assert(url == signed)
    downloads = downloads + 1
    return done({ status = 200, headers = {}, body = "GIF89a\1\0\1\0\128\0\0\255\0\0\0\0\0,\0\0\0\0\1\0\1\0\0\2\2D\1\0;" })
  end
  naive.system = function(argv, opts, done)
    assert(argv[1] == "gh" and argv[2] == "auth" and argv[3] == "token" and argv[5] == "github.com")
    done({ code = 0, stdout = "test-token\n" })
  end
  naive.net.request = function(url, opts, done)
    local path = url:match("^https://api%.github%.com/(.+)$")
    if not path then return image(url, opts, done) end
    assert(opts.redirect == false and opts.headers.Authorization == "Bearer test-token")
    local reply
    if path:match("/files%?") then
      files = files + 1
      reply = { { filename = "src/main.lua", additions = 1, deletions = 1, patch = "@@ -1 +1 @@\n-old\n+new = function() return 42 end\n@@ -9 +9 @@\n-x\n+y" } }
    elseif path == "graphql" then
      local input = naive.json.decode(opts.body)
      local vars = input.variables
      local function page(item, cursor)
        return { nodes = { item }, pageInfo = { hasNextPage = cursor ~= nil, endCursor = cursor } }
      end
      if input.query:find("ReviewOverview") then
        assert(vars.number == 12 and vars.owner == "example" and vars.name == "repo")
        assert(select(2, input.query:gsub("bodyHTML", "")) == 3)
        local pull = {}
        for key, value in pairs(pr) do pull[key] = value end
        if vars.comments then
          assert(vars.comments == "more" and not vars.withChecks and not vars.withReviews)
          pull.comments = page(pr.comments[1])
          pull.commits, pull.reviews = nil, nil
        else
          reads = reads + 1
          assert(vars.withComments and vars.withChecks and vars.withReviews)
          pull.comments = page(nil, "more")
          pull.reviews = page({ state = "APPROVED", body = "", author = { login = "alice" } })
          pull.commits = { nodes = { { commit = { oid = pr.headRefOid, statusCheckRollup = {
            state = pr.checkState or "SUCCESS", contexts = page(pr.statusCheckRollup[1]),
          } } } } }
        end
        reply = { data = { repository = { pullRequest = pull } } }
      elseif input.query:find("updatePullRequestBranch") then
        assert(vars.input.pullRequestId == "PR12" and vars.input.expectedHeadOid == pr.headRefOid)
        assert(vars.input.updateMethod == "REBASE")
        updated = true
        reply = { data = { updatePullRequestBranch = { pullRequest = { id = "PR12" } } } }
      elseif input.query:find("ReviewCommits") then
        reply = { data = { repository = { pullRequest = {
          headRefOid = pr.headRefOid, baseRefOid = pr.baseRefOid,
          commits = page({ commit = { oid = pr.headRefOid, messageHeadline = "Preview changes" } }),
        } } } }
      elseif input.query:find("ReviewStack") then
        assert(vars.owner == "example" and vars.name == "repo" and vars.below == "main" and vars.above == "feature")
        stacks = stacks + 1
        reply = { data = { repository = { defaultBranchRef = { name = "main" }, below = { nodes = {} },
          above = { nodes = stacked and { { number = 13, title = "Follow up", headRefName = "next",
            baseRefName = "feature", mergeable = "CONFLICTING" } } or {} } } } }
      elseif input.query:find("addPullRequestReviewThreadReply") then
        assert(vars.id == "thread1" and vars.body == "Fixed!")
        replies = replies + 1
        reply = { data = { addPullRequestReviewThreadReply = { comment = { id = "third" } } } }
      elseif vars.id then
        assert(vars.id == "thread1" and vars.after == "next-reply")
        assert(input.query:find("bodyHTML"))
        local more = page({ id = "second", author = { login = "eve" }, body = "Good catch",
          bodyHTML = "<p><strong>Good</strong> catch</p>" })
        if replies > 0 then table.insert(more.nodes, { id = "third", body = "Fixed!" }) end
        reply = { data = { node = { comments = more } } }
      else
        assert(vars.number == 12 and vars.owner == "example" and vars.name == "repo")
        assert(input.query:find("bodyHTML"))
        assert(input.query:find("diffHunk"))
        local threads
        if vars.after then
          assert(vars.after == "next-thread")
          threads = page({
            id = "thread2", path = "src/main.lua", line = naive.json.null, originalLine = 15,
            context = page({ diffHunk = "@@ -14 +15 @@\n-before\n+prior()" }), diffSide = "RIGHT",
            isResolved = true, isOutdated = true, comments = page({ id = "old", body = "Old question" }),
          })
        else
          threads = page({
            id = "thread1", path = "src/main.lua", line = 1, startLine = naive.json.null,
            diffSide = "RIGHT", viewerCanReply = true,
            comments = page({ id = "first", author = { login = "lee" }, body = "Question" }, "next-reply"),
          }, "next-thread")
          if another_thread then
            threads.nodes[2] = {
              id = "another", path = "src/main.lua", line = 1, diffSide = "RIGHT", isResolved = true,
              comments = page({ id = "another-first", body = "Already fixed" }),
            }
          end
        end
        reply = { data = { repository = { pullRequest = { headRefOid = pr.headRefOid, reviewThreads = threads } } } }
      end
    else
      local payload = naive.json.decode(opts.body)
      if path == "repos/example/repo/issues/12/comments" then
        assert(opts.method == "POST" and payload.body == "Nice work!")
        posts, reply = posts + 1, { id = 99 }
      elseif path == "repos/example/repo/pulls/12/reviews" then
        assert(opts.method == "POST" and payload.event == "APPROVE" and payload.commit_id == pr.headRefOid)
        approvals, reply = approvals + 1, { state = "APPROVED" }
      else
        assert(path == "repos/example/repo/pulls/12/merge" and opts.method == "PUT")
        assert(payload.sha == pr.headRefOid and payload.merge_method == "squash")
        assert(payload.commit_title == "My title" and payload.commit_message == "My message")
        merges, pr.state, reply = merges + 1, "MERGED", { merged = true }
      end
    end
    done({ status = 200, headers = {}, body = naive.json.encode(reply) })
  end
]])
review:click(41, 4)
eventually(review, function() return review:screen():find("Preview changes") end)
do
  local count = 0
  for x, _, char in review:cells() do
    if x == 57 and char == "│" then
      count = count + 1
    end
  end
  assert(count == 23, review:screen())
end
assert(review:screen():find("Comments 1") and review:screen():find("Checks ✓"), review:screen())
assert(review:screen():find("Preview changes") and review:screen():find("Ready for review"), review:screen())
assert(review:screen():find("☑ Build") and not review:screen():find("template"), review:screen())
assert(not review:screen():find("<details>") and not review:screen():find("Files %(1%)"), review:screen())
eventually(review, function() return review:screen():find("▀") end)
local ix, iy
for x, y, char in review:cells() do
  if char == "▀" then ix, iy = x, y break end
end
assert(ix >= 58 and review:screen():find("Preview image"), review:screen())
review:click(ix, iy)
assert(review:screen():find("Esc close") and review:screen():find("1×1"), review:screen())
review:feed("<Esc><CR>")
assert(review:screen():find("Esc close"), review:screen())
review:feed("q")
review:feed("X")
review:lua('assert(at:match("^image:"))')
review:feed("gg")
review:feed("X")
review:lua('assert(at == "Overview")')
review:lua("assert(downloads == 1 and lookups == 1)")
assert(not review:screen():find("Overview %(gb%)"), review:screen())
review:resize(116, 10)
assert(review:screen():find("Preview changes"))
review:scroll(80, 4, "down")
assert(not review:screen():find("Preview changes") and review:screen():find("Ready for review"), review:screen())
review:scroll(80, 4, "up")
assert(review:screen():find("Preview changes"))
review:feed("ggX")
review:lua('assert(at == "Overview")')
review:resize(170, 24)
assert(review:screen():find("Overview %(gb%)") and review:screen():find("Checks %(gs%)"), review:screen())
review:resize(116, 24)
review:lua("assert(files == 0)")
assert(not review:screen():find("Looks good!"), review:screen())
review:click(98, 1)
review:feed("X")
review:lua('assert(at == "Checks")')
assert(review:screen():find("1/1 passed", 1, true) and review:screen():find("Build  success"), review:screen())
assert(not review:screen():find("src/main.lua"), review:screen())
review:lua([[
  external = require("naive.links").external
  require("naive.links").external = function(url) opened = url end
]])
review:feed("jgoX")
review:lua([[
  assert(opened == "https://github.com/example/repo/pull/12")
  require("naive.links").external = external
  assert(at == "job:Build")
]])
review:feed("]][[")
review:feed("X")
review:lua('assert(at == "job:Build")')
review:click(74, 1)
assert(review:screen():find("▎ new", 1, true), review:screen())
review:click(77, 3)
assert(not review:screen():find("▎ new", 1, true), review:screen())
review:click(77, 3)
assert(review:screen():find("▎ new", 1, true), review:screen())
assert(review:screen():find("1 reply") and not review:screen():find("Question"), review:screen())
local keyword, removed = false, false
for _, _, char, fg, bg in review:cells() do
  if char == "f" and fg == "#c1a3ff" and bg == "#18332b" then keyword = true end
  if char == "▎" and bg == "#3e212a" then removed = true end
end
assert(keyword and removed, "Syntax colors and diff backgrounds should coexist")
review:click(77, 7)
assert(review:screen():find("Good catch"), review:screen())
review:feed("jj<Tab>")
review:feed("X")
review:lua('assert(at == "inline:thread1")')
assert(not review:screen():find("Question"), review:screen())
review:lua("poll()")
eventually(review, function() return review:lua("=reads >= 2") == "true" end)
review:lua("assert(reads == 2 and files == 1 and stacks == 1)")
assert(review:screen():find("▎ new", 1, true), review:screen())
review:click(77, 3)
assert(not review:screen():find("▎ new", 1, true), review:screen())
review:click(84, 1)
assert(review:screen():find("Looks good!") and review:screen():find("src/main.lua:1"), review:screen())
assert(review:screen():find("Good catch") and review:screen():find("Outdated"), review:screen())
assert(review:screen():find("▀"), review:screen())
review:lua("assert(downloads == 1 and lookups == 1)")
assert(not review:screen():find("Old question"), review:screen())
assert(review:screen():find("− old.*%+ new = function.*Question"), review:screen())
assert(not review:screen():find("prior", 1, true), review:screen())
do
  local before = assert(review:screen():match("^(.-)r Reply"), review:screen())
  local _, row = before:gsub("\n", "")
  review:click(64, row)
end
assert(review:screen():find("Reply #12", 1, true), review:screen())
review:feed("<Esc>")
review:lua("assert(replies == 0)")
review:feed("gcjjjjgd")
assert(not review:screen():find("Looks good!"), review:screen())
review:feed("X")
review:lua('assert(at == "patch:R1:hunk:1,1:src/main.lua", at)')
review:feed("gc")
review:feed("X")
review:lua('assert(at == "thread:thread1")')
review:lua([[
  numbered = naive.ui.diff
  naive.ui.diff = function(lines, width, opts)
    opts.numbers = false
    return numbered(lines, width, opts)
  end
]])
review:resize(38, 24)
assert(not review:screen():find("\n│"), review:screen())
review:feed("gd")
review:feed("X")
review:lua('assert(at == "patch:R1:hunk:1,1:src/main.lua", at)')
review:feed("gc")
review:feed("X")
review:lua('assert(at == "thread:thread1")')
review:lua("naive.ui.diff = numbered")
review:feed("gg/good CATCH<CR>")
review:lua('assert(notice == "No matches for good CATCH", notice)')
review:feed("/good catch<CR>X")
review:lua('assert(at == "thread:thread1:second:1", at)')
review:feed("yiw")
review:lua('assert(naive.registers.get().text == "Good", naive.registers.get().text)')
review:feed("G?main.lua:1<CR>X")
review:lua('assert(at == "thread:thread2", at)')
review:feed("za")
assert(review:screen():find("prior%(%)") and review:screen():find("Old question"), review:screen())
review:feed("za")
assert(not review:screen():find("prior", 1, true), review:screen())
review:feed("nX")
review:lua('assert(at == "thread:thread1", at)')
review:resize(116, 24)
review:feed("<Tab>jgd")
review:feed("X")
review:lua('assert(at == "thread:thread2" and notice:find("Outdated thread"))')
review:feed("gs")
review:feed("X")
review:lua('assert(at == "job:Build")')
review:feed("gb")
review:feed("X")
review:lua('assert(at == "Overview")')
assert(review:screen():find("Preview changes") and not review:screen():find("Old question"), review:screen())
review:feed("gd")
review:feed("X")
review:lua('assert(at == "patch:R1:hunk:1,1:src/main.lua")')
review:feed("<C-h>")
review:click(84, 1)
review:feed("X")
review:lua('assert(at == "thread:thread2")')
review:click(74, 1)
review:feed("X")
review:lua('assert(at == "patch:R1:hunk:1,1:src/main.lua")')
assert(review:screen():find("▎ new", 1, true), review:screen())
review:click(110, 22)
assert(review:screen():find("Confirm merge"), review:screen())
review:lua('pr.headRefOid = string.rep("b", 40); poll()')
eventually(review, function() return review:lua("=reads") == "3" end)
review:feed("s<CR>")
review:lua("assert(reads == 3 and merges == 0)")
review:feed("g?")
assert(review:screen():find("Review keys"), review:screen())
review:feed("<Esc>z1")
assert(not review:screen():find("src/main.lua"), review:screen())
review:feed("z2")
assert(review:screen():find("src/main.lua") and not review:screen():find("@@"), review:screen())
review:feed("z3")
assert(review:screen():find("@@") and not review:screen():find("▎ new", 1, true), review:screen())
review:feed("]c")
assert(review:screen():find("▎ new", 1, true), review:screen())
review:feed("]c")
review:feed("X")
review:lua('assert(at == "hunk:9,9:src/main.lua")')
review:feed("[c<Tab>")
review:feed("X")
review:lua('assert(at == "hunk:1,1:src/main.lua")')
assert(not review:screen():find("▎ new", 1, true), review:screen())
review:feed("z4")
assert(review:screen():find("▎ new", 1, true) and review:screen():find("▎ y", 1, true), review:screen())
review:feed("gg3jVj")
assert(review:screen():find("V-LINE", 1, true), review:screen())
review:feed("y")
review:lua([[
  local copied = naive.registers.get().text
  assert(copied == "-old\n+new = function() return 42 end", copied)
  assert(naive.ui.cursor().list and not naive.ui.cursor().anchor)
]])
local function yank(keys, expected)
  review:feed(keys)
  review:wait(20)
  assert(review:inspect().clipboard == expected, tostring(review:inspect().clipboard) .. "\n" .. review:screen())
end
review:lua([[
  snapshot = naive.windows.current().state.document
  revision = snapshot.buffer.revision
]])
yank("gg4j0viwy", "new")
yank("0vly", "ne")
yank("gg3j0<C-v>jly", "ol\nne")
yank("gg4j0yy", "+new = function() return 42 end")
yank("0yih", "@@ -1 +1 @@\n-old\n+new = function() return 42 end")
review:feed("gg4j0f=lhlX")
review:lua('assert(byte == 5 and at:match("^patch:R1:"))')
review:resize(32, 18)
review:feed("0jX")
review:lua('assert(byte > 0 and at:match("^patch:R1:"), at)')
review:feed("kX")
review:lua('assert(byte == 0 and at:match("^patch:R1:"))')
review:feed("gjX")
review:lua('assert(at == "inline:thread1")')
review:feed("gk0")
review:lua('naive.keymap.set("n", "j", "gj")')
review:feed("jX")
review:lua([[
  assert(at == "inline:thread1")
  naive.keymap.set("n", "j", naive.motions.row_down)
]])
review:feed("gk0jX")
review:lua('assert(byte > 0 and at:match("^patch:R1:"))')
review:feed("V")
review:resize(116, 24)
yank("y", "+new = function() return 42 end")
review:lua([[
  assert(snapshot == naive.windows.current().state.document and snapshot.buffer.revision == revision)
]])
review:feed("v")
review:click(84, 1)
review:lua("assert(not naive.ui.cursor().anchor)")
review:click(74, 1)
review:lua("assert(naive.ui.cursor().anchor)")
review:feed("<Esc>gg")
review:lua("another_thread = true")
review:feed("R")
review:lua("assert(reads == 4)")
review:feed("]cjjjjgdgc")
review:feed("X")
review:lua('assert(at == "thread:another")')
assert(review:screen():find("Already fixed"), review:screen())
review:feed("[[z4")
review:lua([[
  pr.id, pr.viewerCanUpdateBranch = "PR12", true
  naive.sessions.follow_up = function(id, text)
    assert(id == 1 and text:find("https://github.com/example/repo/pull/12", 1, true))
    assert(text:find(pr.headRefOid, 1, true))
    sent = true
  end
]])
review:feed("RuRebase<CR><Esc>")
review:lua("assert(not updated)")
review:feed("uRebase<CR><CR>")
review:wait(30)
review:lua('assert(updated); pr.mergeable = "CONFLICTING"')
review:feed("Rgf<Esc>")
review:feed("fa")
assert(review:inspect().dialog == naive.json.null)
review:lua("assert(not sent)")
review:feed("gf<CR>")
review:lua('assert(sent); pr.mergeable = "MERGEABLE"; pr.viewerCanUpdateBranch = false')
review:feed("R")
review:feed("c<Esc>a<Esc>ms<Esc>")
review:lua("assert(posts == 0 and approvals == 0 and merges == 0)")
review:feed("]cjjjrFixed!<CR>")
review:wait(20)
review:lua("assert(replies == 1)")
eventually(review, function() return review:screen():find("Fixed!", 1, true) end)
review:feed("cNice work!<CR>")
review:wait(20)
review:feed("a<CR>")
review:wait(20)
review:lua("assert(posts == 1 and approvals == 1)")
review:lua('pr.checkState = "PENDING"; pr.statusCheckRollup[1].conclusion = "QUEUED"')
review:feed("msw")
assert(review:screen():find("Confirm squash after checks"), review:screen())
review:feed("<CR>")
eventually(review, function() return review:screen():find("Waiting for checks") end)
review:feed("m")
assert(review:screen():find("Merge canceled"), review:screen())
review:feed("msw<CR>")
review:lua('pr.checkState = "FAILURE"; poll()')
eventually(review, function() return review:screen():find("checks failed") end)
review:lua('pr.checkState = "PENDING"')
review:feed("mrw<CR>")
review:lua('pr.baseRefOid = "new"; poll()')
eventually(review, function() return review:screen():find("Merge canceled · PR changed") end)
review:feed("mstMy title<CR>bMy message<CR>w<CR>")
review:lua('pr.statusCheckRollup[1].conclusion = "SUCCESS"; poll()')
review:wait(20)
review:lua('assert(merges == 0); pr.checkState = "SUCCESS"; poll()')
eventually(review, function() return review:screen():find("MERGED") end)
review:lua('assert(merges == 1); pr.state = "OPEN"; poll()')
eventually(review, function() return review:screen():find("Merge…") end)
review:feed("mstMy title<CR>bMy message<CR>")
assert(review:screen():find("Confirm squash") and review:screen():find("My message"), review:screen())
review:lua("assert(merges == 1)")
review:feed("<CR>")
review:wait(20)
review:lua("assert(merges == 2)")
assert(review:screen():find("MERGED") and not review:screen():find("Merge…"), review:screen())
review:resize(80, 15)
assert(review:screen():find("Overview") and not review:screen():find("Overview %(gb%)"), review:screen())
review:feed("[[")
assert(review:screen():find("Preview changes"), review:screen())
review:resize(66, 15)
review:feed("]]")
assert(review:screen():find("Files %(1%)"), review:screen())
review:feed("q")
review:wait(20)
assert(not review:screen():find("Files %(1%)") and review:screen():find("PR #12"), review:screen())

review:lua([[
  local open = require("naive.links").open
  request = naive.net.request
  naive.net.request = function(_, _, done) late = done end
  open("https://github.com/example/repo/pull/13")
]])
eventually(review, function() return review:lua("=type(late) == 'function'") == "true" end)
review:lua([[
  naive.net.request = request
  pr.state = "OPEN"
  require("naive.links").open("https://github.com/example/repo/pull/12")
]])
eventually(review, function() return review:screen():find("Preview changes") end)
review:lua([[late({ error = "Stale failure" })]])
assert(review:screen():find("Preview changes") and not review:screen():find("Stale failure"), review:screen())
review:resize(116, 24)
review:feed("gcjgdj<Tab>X")
review:lua([[
  assert(at == "inline:thread1")
  first = naive.windows.current()
  poll_first = poll
  previous_reads = reads
  require("naive.links").open("https://github.com/example/repo/pull/12/")
]])
review:feed("X")
review:lua([[
  assert(naive.windows.current().id == first.id and first.uri == "github://example/repo/pull/12")
  assert(at == "inline:thread1" and reads == previous_reads)
  naive.windows.split("down")
]])
review:feed("X")
review:lua([[
  local copy = naive.windows.current()
  assert(copy.id ~= first.id and copy.resource == first.resource)
  assert(at == "Overview" and reads == previous_reads)
]])
review:feed("gdX")
review:lua([[
  assert(at == "Changes")
  assert(naive.windows.current().state.document.buffer == first.state.document.buffer)
]])
review:feed("z1gs<C-w>x<C-w>z")
assert(review:screen():find("CI results") and not review:screen():find("Files %(1%)"), review:screen())
review:feed("q")
review:feed("X")
review:lua('assert(naive.windows.current().id == first.id and at == "inline:thread1")')

review:open("/work/other")
review:submit("Review another PR")
review:notify("reply", { session = 2, text = "Ready" })
review:lua([[require("naive.links").open("https://github.com/example/repo/pull/12")]])
eventually(review, function() return review:screen():find("Preview changes") end)
review:feed("gs")
review:lua('assert(naive.windows.current().resource ~= first.resource); naive.sessions.focus(1)')
assert(review:screen():find("Good catch"), review:screen())
review:feed("X")
review:lua('assert(naive.windows.current().id == first.id and at == "inline:thread1")')
review:feed("gb")
review:lua("naive.sessions.focus(2)")
assert(review:screen():find("CI results"), review:screen())
review:lua('pr.checkState = "PENDING"')
review:feed("msw<CR>")
review:lua("poll_second = poll; before = reads; naive.sessions.focus(1); poll_second()")
eventually(review, function() return review:lua("=reads > before") == "true" end)
review:lua("naive.sessions.focus(2)")
assert(review:screen():find("Waiting for checks"), review:screen())
review:lua([[
  pr.checkState = "SUCCESS"
  naive.net.request = function(url, opts, done)
    naive.net.request = request
    resume_read = function() request(url, opts, done) end
  end
]])
review:feed("R")
eventually(review, function() return review:lua("=resume_read ~= nil") == "true" end)
review:feed("q")
review:lua('resume_read(); before = reads; poll_second(); poll_first()')
review:wait(20)
assert(not review:screen():find("Files %(1%)"), review:screen())
review:lua([[
  assert(reads == before)
  naive.net.request = function(_, _, done) done({ status = 401, body = '{"message":"Login expired"}' }) end
  naive.sessions.focus(1)
]])
eventually(review, function() return review:screen():find("Login expired") end)
assert(review:screen():find("Preview changes") and not review:screen():find("Merge…"), review:screen())

review:lua([[
  naive.net.request = request
  pr.comments[1] = {
    id = "finding", author = { login = "chatgpt-codex-connector" }, createdAt = os.date("!%Y-%m-%dT%H:%M:%SZ"),
    body = "Check focus\n<details><summary>About Codex in GitHub</summary>More information</details>",
    bodyHTML = "<p>Check focus</p><details><summary>About Codex in GitHub</summary>More information</details>",
  }
]])
review:feed("Rgcgg")
eventually(review, function() return review:screen():find("Show full comment") end)
review:feed("jj<Tab>X")
review:lua('assert(at == "comment:finding")')
assert(not review:screen():find("Check focus") and not review:screen():find("Show full comment"), review:screen())
review:feed("<CR>jj<CR>")
assert(review:screen():find("Show summary") and review:screen():find("More information"), review:screen())
review:feed("j<CR>")
assert(review:screen():find("Show full comment") and not review:screen():find("More information"), review:screen())

do
  local app = naive.headless.new({ width = 120, height = 26 })
  app:open("/work/review")
  app:lua([[
    local api = require("naive.review.api")
    head = "aaa"
    api.read = function(_, done)
      done({ title = "Example", headRefName = "feature", baseRefName = "main", headRefOid = head,
        baseRefOid = "b", state = "OPEN", additions = 1, deletions = 1, changedFiles = 1,
        statusCheckRollup = { { id = "build", name = "Build", conclusion = "SUCCESS",
          detailsUrl = "https://github.com/demo/demo/actions/runs/1/job/7",
          checkSuite = { workflowRun = { id = "workflow", runNumber = 7 } } } } })
    end
    api.stack = function(_, done) done({}) end
    api.threads = function(_, done) done({}) end
    api.commits = function(_, done) done({ { oid = head, messageHeadline = "Rename" } }) end
    local function files()
      return { { filename = "code.lua", additions = 1, deletions = 1,
        patch = "@@ -1 +1 @@\n-old\n+" .. head } }
    end
    api.patch = function(_, oid, done) assert(oid == head); done(files()) end
    api.files = function(_, done) done(files()) end
    require("naive.links").open = function(url) opened = url end
    require("naive.review").open("https://github.com/demo/demo/pull/1")
  ]])
  app:feed("Rghj<CR>")
  assert(app:screen():find("▎ aaa", 1, true), app:screen())
  app:feed("Gyih")
  app:wait(20)
  assert(app:inspect().clipboard == "@@ -1 +1 @@\n-old\n+aaa")
  app:feed("gsj<CR>jR<CR>")
  app:lua('assert(opened == "https://github.com/demo/demo/actions/runs/1/job/7")')
  app:feed("gdz4G0viwy")
  app:wait(20)
  assert(app:inspect().clipboard == "aaa")
  app:feed("V")
  app:lua([[
    local selected
    assert(naive.ui.document_action(naive.ui.cursor().list,function(c) selected=c.reader end))
    assert(selected:copy() == "+aaa")
    saved = selected
    naive.windows.current().state.model.refresh()
  ]])
  app:lua([[
    assert(not saved:copy())
    local current
    assert(naive.ui.document_action(naive.ui.cursor().list,function(c) current=c.reader end))
    assert(current:copy() == "+aaa")
    head = "bbb"
    naive.windows.current().state.model.refresh()
  ]])
  app:lua([[
    assert(not naive.ui.cursor().anchor)
    assert(naive.registers.get().text == "aaa")
  ]])
  app:wait(20)
  assert(app:inspect().clipboard == "aaa")
end

local results = naive.headless.new({ width = 110, height = 25 })
results:open("/work/tests")
results:lua([[
  local ui = require("naive.ui")
  closed = {}
  report = naive.resources.create {
    title = "Test results",
    on_close = function(id) closed[id] = true end,
    render = function(win)
      local rows={}
      for i=1,20 do rows[i]={id=tostring(i),text={naive.ui.span("Case " .. i)}} end
      return require("naive.ui.rows").view(win.resource,"cases", { q={function() naive.windows.close() end} }):document(rows,{key="cases",reader=win:key("cases"),title="Test results"})
    end,
  }
  naive.windows.open(report, { split = "right" })
]])
results:feed("jj")
results:lua('a = naive.windows.current(); naive.windows.open(report, { tab = true })')
results:feed("jjjj")
results:lua([[
  b = naive.windows.current()
  hidden_key = naive.ui.cursor().list
  assert(a.id ~= b.id and b.resource == report)
  assert(naive.tabs.count() == 2 and not naive.tabs.is_terminal())
  naive.tabs.previous()
]])
results:lua('assert(hidden_key); naive.ui.set_cursor(hidden_key, 9)')
results:lua('assert(tonumber(naive.ui.document_state(naive.ui.cursor().list).cursor.item) == 3 and not closed[b.id]); naive.tabs.next()')
results:lua('assert(tonumber(naive.ui.document_state(naive.ui.cursor().list).cursor.item) == 5 and not closed[a.id])')
results:feed("q")
results:wait(25)
results:lua('assert(closed[b.id] and not closed[a.id] and tonumber(naive.ui.document_state(naive.ui.cursor().list).cursor.item) == 3)')
results:feed("q")
results:wait(25)
results:lua('assert(closed[a.id]); naive.windows.open(report, { split = "down" })')
results:lua('assert(naive.windows.current().id ~= a.id and tonumber(naive.ui.document_state(naive.ui.cursor().list).cursor.item) == 1)')

local browser = naive.headless.new({ width = 130, height = 28 })
browser:open("/work/views")
browser:lua([[
  w, r = naive.windows, naive.resources
  transitions, registrations = {}, 0
  local function count() registrations = registrations + 1 end
  naive.windows.opened:on(count)
  naive.windows.opened:on(count)
  function report()
    return r.get_or_create {
      uri = "tests://package",
      setup = function(resource)
        for _, event in ipairs({ "visible", "hidden", "dispose" }) do
          resource:on(event, function(e)
            assert(e.resource == resource)
            table.insert(transitions, event)
          end)
        end
        resource:on("visible", function() error("removed listener") end)()
        resource:on("visible", count, { once = true })
      end,
      render = function(win)
        local rows={}
      for i=1,10 do rows[i]={id=tostring(i),text={naive.ui.span("Test " .. i)}} end
      return require("naive.ui.rows").view(win.resource,"tests"):document(rows,{key="tests",reader=win:key("tests"),title=""})
      end,
    }
  end
  conversation = naive.sessions.list()[1].conversation
  main = w.find { resource = conversation }
  assert(main.visible and main.resource.kind == "conversation")
  w.open(report(), { tab = true })
]])
eventually(browser, function() return browser:lua("=registrations") == "3" end)
browser:feed("jjj")
browser:lua([[
  saved = w.current()
  assert(registrations == 3 and #w.list() == 2)
  assert(saved.resource == report() and saved.uri == "tests://package")
  w.focus(main.id)
]])
browser:wait(25)
browser:lua([[
  assert(w.current().id == main.id and not w.get(saved.id).visible)
  w.open(report(), { reuse = true })
]])
browser:wait(25)
browser:lua([[
  assert(w.current().id == saved.id and tonumber(naive.ui.document_state(naive.ui.cursor().list).cursor.item) == 4 and registrations == 3)
  w.open(saved.resource, { split = "down" })
]])
browser:lua([[
  copy = w.current()
  assert(copy.id ~= saved.id and w.find { resource = report() }.id == copy.id)
  w.close(saved.id)
]])
browser:wait(25)
browser:lua([[
  assert(w.current().id == copy.id and not w.get(saved.id))
  assert(table.concat(transitions, ",") == "visible,hidden,visible")
  w.focus(main.id)
]])
browser:lua("w.close(copy.id)")
browser:wait(25)
browser:lua([[
  assert(w.current().id == main.id and #w.list() == 1 and report() ~= saved.resource)
  assert(table.concat(transitions, ",") == "visible,hidden,visible,hidden,dispose")
  w.open(conversation, { split = "down" })
]])
browser:lua([[
  other = w.current()
  assert(other.resource == conversation and other.id ~= main.id)
  w.open(conversation, { tab = true })
]])
browser:lua([[
  local tab = w.current()
  assert(tab.independent and tab.resource == conversation and #w.list() == 3)
  assert(not naive.tabs.is_terminal())
  w.close()
]])
browser:lua('assert(w.current().id == other.id and #w.list() == 2)')

browser:lua("w.close(other.id)")
browser:lua("w.open(report(), { replace = main.id })")
browser:lua("assert(#w.list() == 1 and w.current().uri == 'tests://package'); w.close()")
browser:lua("assert(#w.list() == 1 and w.current().resource == conversation and not w.get(main.id))")

browser:lua([[
  function shared()
    return r.get_or_create {
      scope = "client", uri = "tests://package",
      render = function(win)
        local rows={}
      for i=1,1 do rows[i]={id=tostring(i),text={naive.ui.span("Suite")}} end
      return require("naive.ui.rows").view(win.resource,"suite"):document(rows,{key="suite",reader=win:key("suite"),title=""})
      end,
    }
  end
  common, private = shared(), report()
  assert(common ~= private)
  w.open(common)
]])
browser:lua("left = w.current()")
browser:open("/work/another")
browser:lua([[
  assert(w.get(left.id) and not w.get(left.id).visible)
  assert(shared() == common and report() ~= private and not pcall(w.open, private))
  w.open(common, { reuse = true })
]])
browser:lua("assert(w.current().id == left.id and w.current().resource == common)")

local decorated = naive.headless.new({ width = 148, height = 30 })
decorated:open("/work/resources")
decorated:lua([[
  local ui = naive.ui
  W, R = naive.windows, naive.resources
  local session = naive.sessions.list()[1]
  chat, draft = session.conversation, session.draft_resource
  assert(chat.uri == "conversation://" .. session.uuid and chat.id ~= draft.id)
  assert(rawequal(chat, R.get_or_create { uri = chat.uri }))
  assert(R.get_or_create { uri = draft.uri } == draft)
  assert(R.visible(chat) and R.visible(draft) and next(R.states(draft)))
  seen = {}
  function watch(resource)
    seen[resource] = {}
    for _, name in ipairs({ "visible", "hidden", "dispose" }) do
      resource:on(name, function(event)
        table.insert(seen[event.resource], name)
      end)
    end
  end
  watch(chat)
  watch(draft)
  ui.root(function(ctx)
    return naive.tabs.render(ctx, function(win)
      win.state.draws = (win.state.draws or 0) + 1
      local title = win.resource.kind .. " / " .. R.title(win.resource)
      return ui.column {
        ui.text({ title }, { key = "heading", height = 1 }),
        win:view(),
      }
    end)
  end)
]])
decorated:feed("<prefix>%")
decorated:wait(25)
decorated:lua([[
  term = naive.terminals.list()[1].resource
  assert(R.visible(term) and not R.visible(draft) and seen[draft][1] == "hidden")
  assert(rawequal(term, R.get_or_create { uri = term.uri }))
  watch(term)
  report = R.get_or_create {
    uri = "checks://project", title = "Checks",
    render = function(win)
      local rows={}
      for i=1,1 do rows[i]={id=tostring(i),text={naive.ui.span("All tests passed")}} end
      return require("naive.ui.rows").view(win.resource,"body"):document(rows,{key="body",reader=win:key("body"),title=""})
    end,
  }
  watch(report)
  W.open(report, { state = { marker = true } })
]])
decorated:wait(25)
for _, label in ipairs({ "conversation / Agent", "terminal / shell", "checks / Checks", "All tests passed" }) do
  assert(decorated:screen():find(label, 1, true), decorated:screen())
end
decorated:lua([[
  assert(#W.list() == 3 and W.current().state.marker)
  for _, resource in ipairs({ chat, term, report }) do
    local win = W.find { uri = resource.uri }
    assert(rawequal(win.resource, resource) and win.state.draws >= 1)
    assert(R.visible(resource) and R.states(resource)[win.id] == win.state)
  end
  W.zoom()
]])
decorated:wait(25)
decorated:lua([[
  assert(not R.visible(chat) and not R.visible(term) and R.visible(report))
  assert(seen[chat][1] == "hidden" and seen[term][1] == "hidden")
  assert(next(R.states(chat)) and next(R.states(term)))
  W.zoom()
]])
decorated:wait(25)
decorated:lua([[
  assert(seen[chat][2] == "visible" and seen[term][2] == "visible")
  W.close(W.find { resource = term }.id)
]])
decorated:wait(25)
decorated:lua([[
  assert(not next(R.states(term)) and not R.visible(term))
  assert(table.concat(seen[term], ",") == "hidden,visible,hidden")
  W.open(term, { split = "down", state = { resumed = true } })
]])
decorated:wait(25)
decorated:lua([[
  assert(W.current().state.resumed and R.visible(term) and seen[term][4] == "visible")
  W.close(W.find { resource = report }.id)
]])
decorated:wait(25)
decorated:lua('assert(table.concat(seen[report], ",") == "visible,hidden,dispose")')

local root_view = naive.headless.new({ width = 80, height = 20 })
root_view:open("/work/layout")
root_view:lua([[
  local ui = naive.ui
  resource = naive.resources.create {
    title = "Outline",
    render = function(win)
      local rows={}
      for i=1,1 do rows[i]={id=tostring(i),text={naive.ui.span("Root view")}} end
      return require("naive.ui.rows").view(win.resource,"outline"):document(rows,{key="outline",reader=win:key("outline"),title=""})
    end,
  }
  assert(naive.resources.get_or_create { uri = resource.uri } == resource)
  ui.root(function(ctx)
    return ui.windows {
      key = "outline", resource = resource,
      render = function(win)
        return ui.column {
          win:view(),
          ui.input { key = "draft", buffer = ctx.session.draft_resource, height = 3, on_submit = function() end },
        }
      end,
    }
  end)
]])
assert(root_view:screen():find("Root view"), root_view:screen())
root_view:lua([[
  assert(naive.windows.current().resource == resource and naive.resources.visible(resource))
  assert(naive.resources.visible(naive.sessions.list()[1].draft_resource))
]])

do
  local app = naive.headless.new({ width = 100, height = 30 })
  app:open("/work/colors")
  app:submit("hello")
  app:notify("reply", { session = 1, text = "Compare the colors" })
  app:feed("<Esc>")
  local function backgrounds()
    local seen = {}
    for x, y, _, _, bg in app:cells() do
      if x < 50 and y < 28 then seen[#seen + 1] = bg or "none" end
    end
    return table.concat(seen, " ")
  end
  local undimmed = backgrounds()
  app:feed(":colorscheme<CR>")
  assert(app:screen():find("Colorscheme") and backgrounds() == undimmed)
  app:feed("<C-c>:projects<CR>")
  assert(app:screen():find("Switch project") and backgrounds() ~= undimmed)
  app:feed("<C-c>")
  assert(backgrounds() == undimmed)
end

do
  local app = naive.headless.new({ width = 100, height = 30 })
  app:open("/work/surfaces")
  app:feed("<Esc>")
  app:lua([[
    naive.colorscheme("paper", { overrides = {
      float = { bg = "#111111" }, popover = { bg = "#222222" }, custom = { bg = "#333333" },
    } })
    function open_float(dim, background)
      naive.ui.float({ mode = "normal", render = function()
        return { x = 40, y = 5, width = 20, height = 5, dim = dim, background = background, view = naive.ui.text("") }
      end })
    end
  ]])
  local function colors(column, row)
    local surface, backdrop
    for x, y, _, _, bg in app:cells() do
      if x == column and y == row then surface = bg end
      if x == 60 and y == 20 then backdrop = bg end
    end
    return surface, backdrop
  end
  local _, plain = colors(0, 0)
  local dimmed
  for _, case in ipairs({
    { "nil", "nil", "#111111", true },
    { "true", '"popover"', "#222222", true },
    { "true", '"custom"', "#333333", true },
    { "false", "nil", "#111111", false },
    { "false", '"popover"', "#222222", false },
    { "false", '"custom"', "#333333", false },
  }) do
    app:lua(("naive.keymap.set('n', 'Z', function() open_float(%s, %s) end)"):format(case[1], case[2]))
    app:feed("Z")
    local surface, backdrop = colors(45, 7)
    assert(surface == case[3], case[1] .. " " .. case[2] .. ": " .. tostring(surface))
    if case[4] then
      dimmed = dimmed or backdrop
      assert(backdrop == dimmed and backdrop ~= plain)
    else
      assert(backdrop == plain)
    end
    app:feed("<Esc>")
  end
  for _, case in ipairs({ { "nil", "#111111" }, { '"popover"', "#222222" } }) do
    app:lua(([[remove = naive.ui.float { focusable = false, dim = true, background = %s,
      x = 40, y = 5, width = 20, height = 5, view = naive.ui.text("") }]]):format(case[1]))
    local surface, backdrop = colors(45, 7)
    assert(surface == case[2] and backdrop == plain)
    app:lua("remove()")
  end
  app:feed("<C-w>r")
  assert(colors(1, 28) == "#222222", app:screen())
  app:feed("<Esc>")
  app:lua('naive.notify("Saved")')
  assert(colors(97, 1) == "#222222", app:screen())
end

do
  local function bordered(border, keys, width, height)
    local app = naive.headless.new({ width = width or 100, height = height or 30 })
    app:open("/work/borders")
    app:submit("hello")
    app:notify("reply", { session = 1, text = "Compare the borders" })
    app:lua(([[
      if %q ~= "default" then naive.ui.card.border = %q end
      naive.keymap.set("n", "Z", function()
        naive.ui.float { mode = "normal", render = function()
          return { width = 12, height = 3, view = naive.ui.frame {
            title = "Name", border = %q ~= "default" and %q or nil, naive.ui.text("body"),
          } }
        end }
      end)
    ]]):format(border, border, border, border))
    app:feed("<Esc>" .. keys)
    if keys == " " then app:wait(500) end
    return app:screen()
  end
  for border, corners in pairs({
    single = { "┌Name──────┐", "│body      │", "└──────────┘" },
    rounded = { "╭Name──────╮", "│body      │", "╰──────────╯" },
    double = { "╔Name══════╗", "║body      ║", "╚══════════╝" },
  }) do
    local text = bordered(border, "Z")
    for _, row in ipairs(corners) do assert(text:find(row, 1, true), text) end
  end
  for _, border in ipairs({ "none", "default" }) do
    local text = bordered(border, "Z")
    assert(text:find(" Name", 1, true) and text:find(" body", 1, true), text)
    for _, line in ipairs({ "┌", "╭", "╔" }) do assert(not text:find(line, 1, true), text) end
  end
  for _, size in ipairs({ { 120, 32 }, { 90, 30 }, { 48, 14 } }) do
    for _, keys in ipairs({ ":", "<prefix>s", " n", ":colorscheme<CR>", ":plugins<CR>", "<prefix>,", " " }) do
      local plain = bordered("default", keys, size[1], size[2])
      local boxed = bordered("rounded", keys, size[1], size[2])
      assert(not plain:find("╭", 1, true), plain)
      local _, opened = boxed:gsub("╭", "")
      local _, closed = boxed:gsub("╯", "")
      assert(opened > 0 and opened == closed, keys .. "\n" .. boxed)
      if size[2] >= 20 and keys ~= "<prefix>s" then
        local bare = boxed:gsub("[╭╮╰╯]", "")
        for _, label in ipairs({ "Commands", "Colorscheme", "Plugins", "Rename tab", "Esc close" }) do
          assert((plain:find(label, 1, true) ~= nil) == (bare:find(label, 1, true) ~= nil), boxed)
        end
      end
    end
  end
end

do
  local app = naive.headless.new({ width = 40, height = 14 })
  app:lua([[
    local call = naive.bridge.call
    naive.bridge.call = function(name, args)
      if name ~= "naive.remote.share" then return call(name, args) end
      return args.action == "invite" and { code = "ABCD-1234", address = "work.example.ts.net:8443" } or false
    end
    naive.keymap.set("n", "Z", function() require("naive.remote").share() end)
    naive.keymap.set("n", "X", function() require("naive.review.dialogs").help() end)
  ]])
  app:open("/work/dialogs")
  app:feed("<Esc>Z")
  local function words() return (app:screen():gsub("%s+", " ")) end
  assert(words():find("That computer will be able to do everything you can do here.", 1, true), app:screen())
  assert(words():find("ABCD-1234", 1, true) and words():find("work.example.ts.net:8443", 1, true), app:screen())
  app:resize(40, 8)
  assert(not words():find("you can do here.", 1, true), app:screen())
  app:feed("jjjjjj")
  assert(words():find("you can do here.", 1, true), app:screen())
  app:feed("<Esc>")
  app:resize(60, 18)
  app:feed("X")
  assert(app:screen():find("Patch hunk", 1, true), app:screen())
end

do
  local app = naive.headless.new({ width = 80, height = 20 })
  app:open("/work/gamma")
  app:submit("Review")
  app:notify("reply", { session = 1, text = "First line\nSecond line" })
  local function check(keys, mode, label)
    app:feed(keys)
    assert(app:lua("=naive.mode()") == string.format("%q", mode), app:screen())
    local row = app:screen():match("([^\n]+)%s*$")
    assert(row:find(" " .. label .. " ", 1, true) == 1, row)
  end
  check("<Esc><Esc>", "normal", "NORMAL")
  check("v", "visual", "VISUAL")
  check("<Esc>V", "visual_line", "V-LINE")
  check("<Esc><C-v>", "visual_block", "V-BLOCK")
  check("<Esc>iExample", "insert", "INSERT")
  check("<Esc>v", "visual", "VISUAL")
  check("<Esc>V", "visual_line", "V-LINE")
  check("<Esc><C-v>", "visual_block", "V-BLOCK")
  check("<Esc>R", "replace", "REPLACE")
  check("<Esc>:", "insert", "INSERT")
  check("abc<Esc>v", "visual", "VISUAL")
  check("<Esc><Esc><Esc><C-w>t", "terminal", "TERMINAL")
end
