local t = require("test")

local pending
naive.keymap.set("n", "Z", function()
  pending()
end)

local function act(app, fn)
  pending = fn
  app:feed("Z")
end

local function reply(text)
  naive.sessions.turns = function() return { { items = { { kind = "message", text = text } } } } end
end

t.it("lists distinct web links from the latest replies first and opens the selected URL", function(app)
  app:open("/work/project")
  local url = "https://example.org/wiki/A_(B)?a=1&b=$test#topic"
  naive.sessions.turns = function(id)
    t.eq(1, id)
    return {
      { prompt = "https://prompt.test", items = {
        { kind = "message", text = "Earlier: <https://older.test>." },
      } },
      { items = {
        { kind = "thinking", text = "https://thinking.test" },
        { kind = "tool", text = "https://tool.test" },
        { kind = "message", text = "Try `http://localhost:3000`." },
        { kind = "message", text = "[https://label.test](" .. url .. "), or http://localhost:3000." },
      } },
    }
  end
  local opened
  naive.system = function(argv)
    if argv[1] == "uname" then return { code = 0, stdout = "Darwin\n" } end
    opened = argv
    return { code = 0 }
  end
  app:feed("gl")
  local rows = app:dialog(96, 24).rows
  t.eq(3, #rows)
  assert(rows[1]:find(url, 1, true))
  assert(rows[2]:find("http://localhost:3000", 1, true))
  assert(rows[3]:find("https://older.test", 1, true))
  t.eq(nil, opened)
  app:feed("<CR>")
  t.eq({ "open", url }, opened)
  t.eq(nil, app:dialog())
end)

t.it("filters :links and reports browser errors on click", function(app)
  app:open("/work/project")
  reply("https://a.test and **https://b.test**.")
  naive.system = function(argv)
    if argv[1] == "uname" then return { code = 0, stdout = "Linux\n" } end
    t.eq({ "xdg-open", "https://b.test" }, argv)
    return { code = 1, stderr = "No browser\n" }
  end
  app:feed(":")
  app:filter("links")
  app:feed("<CR>")
  app:filter("b.test")
  t.eq(1, #app:dialog().rows)
  app:click(1)
  t.eq("Cannot open link · No browser", app:notice())
end)

t.it("previews the whole link to tell similar ones apart", function(app)
  app:open("/work/project")
  local prefix = "https://example.org/" .. ("long/"):rep(20)
  reply(prefix .. "one and " .. prefix .. "two")
  app:feed("gl")
  for _, size in ipairs({ { 120, 36 }, { 80, 24 } }) do
    local dialog = assert(app:dialog(table.unpack(size)))
    t.eq(2, #dialog.rows)
    assert(not table.concat(dialog.rows):find("one", 1, true))
    t.eq(prefix .. "one", table.concat(dialog.preview))
  end
  app:feed("<Down>")
  t.eq(prefix .. "two", table.concat(assert(app:dialog(120, 36)).preview))
end)

t.it("leaves the picker closed without a session or supported links", function(app)
  app:feed("gl")
  t.eq("Open a session first", app:notice())
  app:open("/work/project")
  naive.sessions.turns = function()
    local text = "[remote](file://other/tmp/example) mailto:a@test https:// [bad](javascript:test) #anchor"
    return { { items = { { kind = "message", text = text } } } }
  end
  app:feed("gl")
  t.eq("No links in agent replies", app:notice())
  t.eq(nil, app:dialog())
end)

t.it("uses open for file links, paths and web links without an editor", function(app)
  app:open("/work/project")
  local editor = require("naive.editor")
  editor.open = function() return false end
  naive.sessions.turns = function()
    local text = table.concat({
      "[report](file:///tmp/A%20%26%20B.pdf)",
      "[source](./src/main.rs#L22-L24) and `src/main.rs:22:5`",
      "[notes](/tmp/Meeting notes (draft).md:4)",
      "See `README.md`, README.md:42 and /tmp/output.png.",
      "[more](https://example.org/a_(b)#L3)",
      "[option](-a)",
    }, "\n")
    return { { items = { { kind = "message", text = text } } } }
  end
  local opened
  naive.system = function(argv)
    if argv[1] == "uname" then return { code = 0, stdout = "Darwin\n" } end
    if argv[1] == "sh" then return { code = 0, stdout = "text\n" } end
    opened = argv
    return { code = 0 }
  end
  local expected = {
    "/tmp/A & B.pdf", "/work/project/src/main.rs", "/work/project/src/main.rs",
    "/tmp/Meeting notes (draft).md", "/work/project/README.md", "/work/project/README.md",
    "/tmp/output.png", "https://example.org/a_(b)#L3", "/work/project/-a",
  }
  for row, path in ipairs(expected) do
    app:feed("gl")
    t.eq(#expected, #app:dialog(96, 24).rows)
    app:click(row)
    t.eq({ "open", path }, opened)
  end
end)

t.it("preserves deep links and lets users open PRs externally", function(app)
  app:open("/work/project")
  local url = "https://github.com/example/repo/pull/42"
  local opened = {}
  naive.system = function(argv)
    if argv[1] == "uname" then return { code = 0, stdout = "Darwin\n" } end
    t.eq("open", argv[1])
    opened[#opened + 1] = argv[2]
    return { code = 0 }
  end
  local links = require("naive.links")
  links.open(url .. "#discussion_r123")
  links.open(url .. "/files")
  naive.g.github_review = false
  links.open(url)
  t.eq({ url .. "#discussion_r123", url .. "/files", url }, opened)
end)

t.it("lets a plugin claim a link ahead of the defaults and unregister", function()
  local links = require("naive.links")
  local seen = {}
  links.external = function(url) seen[#seen + 1] = "external " .. url end
  local remove = links.register(function(url)
    if url == "test://case/17" then
      seen[#seen + 1] = "test"
      return true
    end
  end)
  links.open("test://case/17")
  links.open("https://example.org")
  remove()
  links.open("test://case/17")
  t.eq({ "test", "external https://example.org", "external test://case/17" }, seen)
end)

t.it("keeps Neovim sockets and RPC on the session host for identical directories", function()
  local editor = require("naive.editor")
  naive.role = "client"
  local host, opened, rpc
  local terminals = {}
  naive.sessions.list = function() return { { host = host } } end
  naive.projects.current = function() return "/work" end
  naive.terminals.list = function() return terminals end
  naive.terminals.open = function(opts)
    opened = opts
    if opts.command then
      terminals[#terminals + 1] = { host = host, command = opts.command, resource = #terminals + 1 }
    end
  end
  naive.host.system = function(argv, opts)
    rpc = { host = opts.host, socket = argv[3] }
    return { code = 0 }
  end
  editor.command = "nvim"
  editor.project()
  host = "studio"
  editor.project()
  t.eq(2, #terminals)
  assert(terminals[1].command[3] ~= terminals[2].command[3])
  table.insert(terminals, 1, { command = terminals[2].command, resource = 3 })
  editor.open("/work/main.lua")
  t.eq(2, opened.resource)
  table.remove(terminals, 1)
  t.eq("studio", rpc.host)
  t.eq(terminals[2].command[3], rpc.socket)
  host = nil
  editor.open("/work/local.lua")
  t.eq(1, opened.resource)
  t.eq(nil, rpc.host)
  t.eq(terminals[1].command[3], rpc.socket)
end)

t.it("stops a remote link from falling through to a local opener when focus changes", function()
  naive.role = "client"
  local host = "studio"
  naive.sessions.list = function() return { { host = host } } end
  local editor = require("naive.editor")
  editor.command = nil
  naive.host.system = function(argv, opts)
    t.eq("studio", opts.host)
    if argv[3] == "command -v nvim" then host = nil end
    return { code = 0, stdout = "text" }
  end
  naive.terminals.open = function() error("unexpected local editor") end
  t.eq(true, editor.open_link("/work/main.lua", {}))
  t.eq(nil, host)
end)

t.it("uses the window resource session host when opening a link with gx", function(app)
  naive.g.hide_sidebar = true
  app:open("/work/local")
  app:panes(120, 30)
  app:turn("Check /work/local/main.rs", "Done")
  local remote_id = app:mount("studio", { { cwd = "/remote/work", title = "Remote" } })[1]
  act(app, function()
    naive.sessions.focus(remote_id)
  end)
  app:turn("Check /remote/work/main.rs", "Done")
  act(app, function()
    naive.sessions.focus(1)
  end)
  app:panes(120, 30)
  local seen = {}
  local links = require("naive.links")
  local remove = links.register(function(link, _, host)
    seen[#seen + 1] = { link = link, host = host }
    return true
  end)
  act(app, function()
    local remote = assert(naive.sessions.list({ id = remote_id })[1])
    naive.windows.open(remote.conversation, { split = "right" })
  end)
  app:panes(120, 30)
  act(app, function()
    local remote = assert(naive.sessions.list({ id = remote_id })[1])
    local win = assert(naive.windows.find { resource = remote.conversation, visible = true })
    t.eq(remote_id, win.resource.session)
    assert(naive.ui.document_action("@window:" .. win.id .. ":naive.history", function(ctx)
      local pos = assert(ctx.document:item_bounds("1/item/0:"))
      ctx.reader:move { item = pos.item, line = pos.line, byte = 6 }
    end))
  end)
  app:panes(120, 30)
  act(app, function()
    local remote = assert(naive.sessions.list({ id = remote_id })[1])
    local win = assert(naive.windows.find { resource = remote.conversation, visible = true })
    assert(naive.ui.document_action("@window:" .. win.id .. ":naive.history", function(ctx)
      links.open_at(ctx)
    end))
  end)
  act(app, function()
    local local_session = assert(naive.sessions.list({ id = 1 })[1])
    local win = assert(naive.windows.find { resource = local_session.conversation, visible = true })
    t.eq(1, win.resource.session)
    assert(naive.ui.document_action("@window:" .. win.id .. ":naive.history", function(ctx)
      local pos = assert(ctx.document:item_bounds("1/item/0:"))
      ctx.reader:move { item = pos.item, line = pos.line, byte = 6 }
    end))
  end)
  app:panes(120, 30)
  act(app, function()
    local local_session = assert(naive.sessions.list({ id = 1 })[1])
    local win = assert(naive.windows.find { resource = local_session.conversation, visible = true })
    assert(naive.ui.document_action("@window:" .. win.id .. ":naive.history", function(ctx)
      links.open_at(ctx)
    end))
  end)
  remove()
  t.eq({
    { link = "/remote/work/main.rs", host = "studio" },
    { link = "/work/local/main.rs", host = false },
  }, seen)
end)

t.it("replaces the default commands and link handlers on reload", function()
  local links = require("naive.links")
  local opened = {}
  local editor <close> = t.stub(require("naive.editor"), {
    open_link = function() opened[#opened + 1] = "editor" end,
  })
  local review <close> = t.stub(require("naive.review"), {
    open = function() opened[#opened + 1] = "review" end,
  })
  local fallback <close> = t.stub(links, {
    external = function() opened[#opened + 1] = "external" end,
  })
  for _ = 1, 2 do
    package.loaded["naive.defaults.commands"] = nil
    require("naive.defaults.commands")
  end
  links.open("https://example.org")
  t.eq({ "review", "editor", "external" }, opened)
end)
