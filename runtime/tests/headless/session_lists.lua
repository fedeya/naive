local function client(size)
  local app = naive.headless.new { width = size and size[1] or 100, height = size and size[2] or 24 }
  local count = 0
  local function session(path, prompt)
    if count == 0 then
      app:open(path)
    else
      app:lua(("naive.sessions.create({ cwd = %q })"):format(path))
    end
    count = count + 1
    app:submit(prompt)
    app:notify("reply", { session = count, text = "Ready" })
  end
  session("/work/alpha", "Fix the parser")
  session("/work/alpha", "Run the tests")
  session("/work/alpha", "Parse the manifest")
  session("/work/beta", "Write the docs")
  app:lua("naive.sessions.focus(2)")
  app:feed("<Esc>")
  return app
end

local function row(app, text)
  local y = 0
  for line in app:screen():gmatch("[^\n]+") do
    local x = line:find(text, 1, true)
    if x and x < 31 then
      return utf8.len(line:sub(1, x - 1)), y
    end
    y = y + 1
  end
  error("missing " .. text .. "\n" .. app:screen())
end

local function heading(app, text)
  return app:screen():match("^ +│[^\n]*\n  " .. text)
end

local function at(app, reader)
  local code = ("local s = naive.ui.document_state(%q); print(s and s.cursor and s.cursor.item)"):format(
    reader or "sessions"
  )
  return (app:lua(code):gsub("\n", ""))
end

local function expect(app, item, reader)
  local found = at(app, reader)
  assert(found == item, ("expected %s, found %s\n%s"):format(item, found, app:screen()))
end

local function register(app, text, kind)
  app:lua(([[
    local got = naive.registers.get()
    assert(got and got.text == %q and got.kind == %q, got and got.kind .. ": " .. got.text or "empty")
  ]]):format(text, kind))
end

local function background(app, y)
  for x, row_, _, _, bg in app:cells() do
    if x == 28 and row_ == y then
      return bg
    end
  end
end

local function color(app, name)
  return app:lua(("=naive.ui.highlight.get(%q).bg"):format(name)):match("#%x+")
end

do
  local app = client()
  app:lua('require("naive.sessions").older_limit = 1')
  app:submit("Keep going")
  app:feed("<Esc>")
  local _, older = row(app, "▸ Older")
  local _, working = row(app, "▾ Working")
  assert(background(app, older) == background(app, working))
  assert(background(app, older) ~= background(app, 1), app:screen())
  local muted = app:lua('=naive.ui.highlight.get("muted").fg'):match("#%x+")
  local labels = 0
  for x, y, _, fg, _, bold in app:cells() do
    if x == 2 and (y == older or y == working) then
      assert(fg == muted and not bold, "section labels keep their muted style")
      labels = labels + 1
    end
  end
  assert(labels == 2)
  app:feed("<C-h>Gk")
  expect(app, "section:working")
  assert(background(app, working) == color(app, "sidebar.selected"))
  assert(background(app, older) == color(app, "sidebar.section"))
end

do
  local app = client()
  assert(app:inspect().focused ~= nil)
  expect(app, "2")
  local x, active = row(app, "Run the tests")
  assert(x == 2 and row(app, "Write the docs") == 2, app:screen())
  assert(background(app, active) == color(app, "sidebar.current"))
  assert(background(app, active + 1) == color(app, "sidebar.current"))

  app:feed("<C-h>")
  assert(background(app, active) == color(app, "sidebar.selected"))
  assert(background(app, active + 1) == color(app, "sidebar.selected"))
  app:feed("gg")
  expect(app, "4")
  assert(background(app, active) == color(app, "sidebar.current"))
  assert(background(app, active + 1) == color(app, "sidebar.current"))
  app:feed("j")
  expect(app, "3")
  app:feed("k")
  expect(app, "4")
  app:feed("G")
  expect(app, "1")

  app:feed("gg/pars<CR>")
  expect(app, "3")
  app:feed("n")
  expect(app, "1")
  app:feed("n")
  expect(app, "3")
  app:feed("N")
  expect(app, "1")
  app:feed("?manifest<CR>")
  expect(app, "3")
  assert(app:inspect().session == 2, "browsing keeps the session")

  app:feed("yy")
  register(app, "Parse the manifest", "line")
  app:feed("ggVGy")
  register(app, "Write the docs\nParse the manifest\nRun the tests\nFix the parser", "line")
  app:feed("gg0ve")
  app:lua("assert(naive.ui.document_state('sessions').anchor)")
  app:feed("y")
  register(app, "Write", "character")

  local x, y = row(app, "Run the tests")
  app:drag(x, y, x + 2, y)
  register(app, "Run", "character")
  assert(app:inspect().mode == "Normal")
  app:lua("assert(not naive.ui.document_state('sessions').anchor)")
  x, y = row(app, "Parse the manifest")
  app:drag(0, y, x + 4, y)
  register(app, "Parse", "character")
  assert(app:inspect().session == 2)
end

do
  local app = client()
  app:lua([[
    local mark = naive.ui.span("◆", "info")
    require("naive.sessions").decorators.progress = function(session)
      if session.id == 4 then return { mark = mark, detail = "1/2" } end
    end
    naive.sessions.set_link(4, "https://github.com/acme/app/pull/42", "open")
  ]])
  assert(app:screen():find("· Write the docs[^\n]*\n  beta +◆ 1/2  #42 │"), app:screen())
  app:click(row(app, "◆"))
  assert(app:inspect().session == 4, app:screen())
  app:feed("<C-h>yy")
  register(app, "Write the docs", "line")
  app:feed(".")
  assert(app:screen():find("\n  Project root +◆ 1/2  #42 │"), app:screen())
  app:feed("-")
  app:drag(30, 5, 16, 5)
  assert(app:screen():find("\n  beta +◆ │"), app:screen())
end

do
  local app = client()
  local x, y = row(app, "Write the docs")
  app:click(x, y + 1)
  assert(app:inspect().session == 4, app:screen())
  expect(app, "4")
  app:lua("assert(not naive.ui.document_state('sessions').focused)")
  app:feed("<C-h>G<CR>")
  assert(app:inspect().session == 1, app:screen())
  expect(app, "1")
  app:feed("<C-h>gg.")
  assert(heading(app, "‹ beta  1"), app:screen())
  expect(app, "4")
  app:feed("-")
  assert(heading(app, "Sessions  4"), app:screen())
  app:feed("-")
  assert(heading(app, "Sessions  4"), app:screen())

  app:feed("gg/parser<CR>")
  expect(app, "1")
  app:feed(".")
  expect(app, "1")
  assert(heading(app, "‹ alpha  3"), app:screen())
  app:click(4, 1)
  assert(heading(app, "Sessions  4"), app:screen())

  app:feed("gg.")
  app:feed("<C-l>")
  app:feed("<C-h>")
  expect(app, "4")
  app:feed("-")
  assert(heading(app, "Sessions  4"), app:screen())
end

do
  local app = client()
  app:submit("Keep going")
  app:feed("<Esc><C-h>gg")
  app:notify("reply", { session = 2, text = "More" })
  app:lua("naive.sessions.set_title(3, 'Read the manifest')")
  expect(app, "4")
  app:feed("<C-l>")
  expect(app, "2")
  app:feed("<C-h>gg")
  app:lua("naive.sessions.focus(1)")
  expect(app, "1")
  app:feed("<C-h>ggV")
  app:feed("<C-l>")
  app:lua("assert(not naive.ui.document_state('sessions').anchor)")
  expect(app, "1")
  app:feed("i")
  assert(app:inspect().mode == "Insert")
  app:type("draft")
  assert(app:lua("=naive.sessions.draft(1)") == '"draft"')
  local x, y = row(app, "Write the docs")
  app:click(x, y)
  assert(app:inspect().session == 4)
  expect(app, "4")
  app:lua("assert(naive.ui.cursor() == nil or naive.ui.cursor().list ~= 'sessions')")
  app:feed("<Esc><C-h>i")
  assert(app:inspect().mode == "Insert")
end

do
  local app = client { 80, 24 }
  app:click(28, 1)
  assert(app:screen():find("Choose project", 1, true), app:screen())
  app:feed("<C-c>")
  app:lua([[
    naive.sessions.set_link(2, "https://github.com/acme/app/pull/42", "open")
    naive.sessions.set_title(2, "Run every test in the workspace twice")
  ]])
  assert(app:screen():find("\n· Run every test in the work… │[^\n]*\n  alpha +#42 │"), app:screen())
  app:feed("<Esc><C-h>yy")
  register(app, "Run every test in the workspace twice", "line")
  app:drag(30, 5, 14, 5)
  assert(
    app:screen():find("\n· Run every … │", 1, true) and app:screen():find("\n  alpha       │", 1, true),
    app:screen()
  )
end

do
  local app = client()
  app:lua("naive.sessions.set_stage(1, 'settled')")
  app:lua("naive.sessions.set_stage(4, 'settled')")
  local _, heading = row(app, "▸ Settled  2")
  assert(background(app, heading) == background(app, heading - 1), "no band without focus")
  assert(background(app, heading) == background(app, 1), "the title dims with its list")
  app:feed("<C-h><C-j>")
  expect(app, "section", "settled")
  assert(background(app, heading) == color(app, "sidebar.selected"))
  app:feed("yy")
  assert(app:screen():find("Nothing to copy", 1, true), app:screen())
  app:feed("<CR>")
  expect(app, "section", "settled")
  assert(app:screen():find("Write the docs[^\n]*\n  beta") and app:screen():find("Fix the parser[^\n]*\n  alpha"), app:screen())
  app:feed("ggVGy")
  register(app, "Write the docs\nFix the parser", "line")
  app:feed("/pars<CR>")
  expect(app, "1", "settled")
  app:feed("<CR>")
  assert(app:inspect().session == 1)
  app:feed("<C-h><C-j>gg")
  expect(app, "section", "settled")
  app:feed("<C-l>")
  expect(app, "1", "settled")
  local x, y = row(app, "▾ Settled")
  app:click(x, y)
  assert(
    app:screen():find("▸ Settled  2", 1, true) and not app:screen():find("Write the docs", 1, true),
    app:screen()
  )
  row(app, "Fix the parser")
  app:lua("naive.sessions.set_stage(1); naive.sessions.set_stage(4)")
  assert(not app:screen():find("Settled", 1, true), app:screen())
  expect(app, "nil", "settled")
end

do
  local app = client()
  app:lua("naive.sessions.set_stage(4, 'settled')")
  app:lua([[
    asked = {}
    local prefetch = naive.sessions.prefetch
    naive.sessions.prefetch = function(id)
      asked[#asked + 1] = tostring(id)
      return prefetch(id)
    end
  ]])
  local function asked(expected)
    local got
    for _ = 1, 50 do
      app:wait(20)
      got = app:lua("print(table.concat(asked, ' '))"):gsub("\n", "")
      if #got >= #expected then
        break
      end
    end
    app:lua("asked = {}")
    assert(got == expected, ("expected %q, found %q"):format(expected, got))
  end
  app:feed("<C-h>")
  asked("2")
  app:feed("j")
  asked("1")
  app:feed("gg")
  asked("3")
  app:feed("<C-j>")
  asked("nil nil")
  app:feed("<CR>j")
  asked("4")
  app:feed("<C-l>")
  asked("nil")
end

do
  local app = client { 160, 24 }
  app:lua([[
    local all = naive.resources.get_or_create { uri = "sessions://all", scope = "client" }
    naive.windows.open(all, { split = "right" })
  ]])
  app:lua([[
    local win = naive.windows.current()
    local own, shared = naive.ui.document_state(win.state.sessions), naive.ui.document_state("sessions")
    assert(own.buffer ~= shared.buffer and own.focused and not shared.focused)
    assert(own.cursor.item == "2" and shared.cursor.item == "2")
    saved = win.state.sessions
  ]])
  app:feed("gg.")
  app:lua([[assert(naive.ui.document_state(saved).cursor.item == "4")]])
  app:feed("-")
  app:lua([[assert(naive.ui.document_state(saved).cursor.item == "4")
    assert(naive.ui.document_state("sessions").cursor.item == "2")]])
  app:feed("/pars<CR><CR>")
  assert(app:inspect().session == 3, app:screen())
end

do
  local app = naive.headless.new { width = 100, height = 24 }
  app:open("/work/alpha")
  for i, prompt in ipairs { "One", "Two", "Three" } do
    if i > 1 then
      app:lua("naive.sessions.create({ cwd = '/work/alpha' })")
    end
    app:submit(prompt)
    app:notify("reply", { session = i, text = "Ready" })
  end
  app:lua("naive.sessions.set_stage(3, 'settled')")
  app:lua("naive.sessions.focus(1)")
  app:lua("naive.sessions.focus(3)")
  app:feed("<Esc>gs")
  assert(app:inspect().session == 3)
  expect(app, "3")
  app:feed("<C-h><CR>")
  assert(app:inspect().session == 3, app:screen())
  app:feed("<C-h>d")
  assert(app:inspect().session ~= 3, app:screen())
  app:feed("<Esc><C-h><C-j><CR>jd")
  assert(app:lua("print(naive.sessions.list({ id = 3 })[1].stage or '')"):gsub("%s+", "") == "", app:screen())
  app:feed("<C-h>kd")
  assert(app:lua("print(naive.sessions.list({ id = 3 })[1].stage or '')"):gsub("%s+", "") == "settled", app:screen())
  app:feed("<C-l><C-^>")
  assert(app:inspect().session == 3, app:screen())
  app:feed("<Esc><C-6>")
  assert(app:inspect().session ~= 3, app:screen())
  app:feed("<Esc><C-l><C-w>v")
  assert(#app:inspect().windows >= 5, app:screen())
  app:feed("<C-w>c")
end

do
  local app = client()
  app:feed("<C-h>gg")
  expect(app, "4")
  app:feed(".")
  expect(app, "4")
  app:feed("-")
  expect(app, "4")
end

do
  local app = client()
  app:lua([[
    naive.sessions.create({ project = "/work/alpha", cwd = "/trees/feature one" })
    local system = naive.host.system
    queries = 0
    naive.host.system = function(cmd, opts, ...)
      if cmd[2] ~= "worktree" then return system(cmd, opts, ...) end
      assert(opts.cwd == "/work/alpha" and table.concat(cmd, " ") == "git worktree list --porcelain -z")
      queries = queries + 1
      return { code = 0, stdout = "worktree /work/alpha\0branch refs/heads/main\0\0"
        .. "worktree /trees/feature one\0branch refs/heads/feature/parser\0\0" }
    end
  ]])
  app:submit("Review changes")
  app:notify("reply", { session = 5, text = "Done" })
  app:feed("<Esc><C-h>")
  app:wait(50)
  app:lua("assert(queries == 0)")
  app:feed(".")
  app:wait(50)
  local screen = app:screen()
  assert(screen:find("Review changes[^\n]*\n  feature/parser"), screen)
  assert(screen:find("Run the tests[^\n]*\n  main"), screen)
  app:lua("assert(queries == 1)")
  app:feed("-")
  assert(app:screen():find("Review changes[^\n]*\n  alpha"), app:screen())
  app:lua("naive.g.statusline_git = false")
  app:feed(".")
  assert(app:screen():find("Review changes[^\n]*\n  feature one"), app:screen())
end

do
  local app = naive.headless.new { width = 100, height = 24 }
  app:open("/repo/packages/app")
  app:lua([[
    local system = naive.host.system
    naive.host.system = function(cmd, opts, ...)
      if cmd[2] ~= "worktree" then return system(cmd, opts, ...) end
      assert(opts.cwd == "/repo/packages/app")
      return { code = 0, stdout = "worktree /repo\0branch refs/heads/main\0\0"
        .. "worktree /repo/trees/feature\0branch refs/heads/feature/parser\0\0"
        .. "worktree /repo/trees/pinned\0detached\0\0" }
    end
  ]])
  app:submit("Check main")
  app:notify("reply", { session = 1, text = "Done" })
  for i, dir in ipairs { "feature", "feature-extra", "pinned" } do
    app:lua(([[
      naive.sessions.create({ project = "/repo/packages/app", cwd = "/repo/trees/%s/packages/app" })
    ]]):format(dir))
    app:submit("Check " .. dir)
    app:notify("reply", { session = i + 1, text = "Done" })
  end
  app:feed("<Esc><C-h>")
  app:wait(50)
  local screen = app:screen()
  assert(screen:find("Check feature [^\n]*\n  feature/parser"), screen)
  assert(screen:find("Check main[^\n]*\n  main"), screen)
  assert(screen:find("Check feature%-extra[^\n]*\n  main"), screen)
  assert(screen:find("Check pinned[^\n]*\n  app"), screen)
end
