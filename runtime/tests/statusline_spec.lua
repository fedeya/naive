local t = require("test")
local statusline = require("naive.components.statusline")

local bar = require("naive.statusline")
local ui = naive.ui

local function draw(node, width)
  local line = node.text(width, 1)[1]
  local text = ""
  for _, span in ipairs(line) do text = text .. span.text end
  assert(naive.str.width(text) <= width, text)
  return text, line
end

local function context()
  local s = { id = 1, active = true, status = "done", provider = "codex", ready = true, cwd = "/work/app" }
  return { active = 1, session = s, sessions = { s }, terminals = {}, width = 120, height = 24 }
end

t.it("renders live modes, Home and notices from the same node", function()
  local mode, notice = "normal"
  naive.mode = function() return mode end
  naive.notice = function() return notice end
  local node = statusline({ width = 120, sessions = {}, terminals = { {} } })
  for key, label in pairs({ normal = "NORMAL", insert = "INSERT", visual = "VISUAL", visual_line = "V-LINE",
      visual_block = "V-BLOCK", replace = "REPLACE", terminal = "TERMINAL" }) do
    mode = key
    local text, spans = draw(node, 120)
    t.eq(" " .. label .. " ", spans[1].text)
    assert(spans[1].bold and text:find("Home") and text:find("Terminals · 1"))
    t.eq(" " .. label:sub(1, 1) .. " ", draw(node, 3))
  end
  notice = "Quit?\nConfirm"
  local text = draw(node, 60)
  assert(text:find("Quit? Confirm", 1, true) and not text:find("Home") and not text:find("Terminals"))
end)

t.it("falls back to normal for missing or unknown modes", function()
  local mode
  naive.mode = function() return mode end
  local node = statusline(context())
  t.eq(" NORMAL ", draw(node, 8))
  mode = "unknown"
  t.eq(" NORMAL ", draw(node, 8))
end)

t.it("allows plugins to replace, insert and prioritize measured variants", function()
  t.eq(naive.statusline, bar)
  local show = true
  bar.register("custom", { priority = 90, cond = function() return show end, render = function()
    return { { ui.span("界界界") }, { ui.span("界") } }
  end })
  bar.setup({ left = { "custom" }, center = {}, right = {}, separators = { item = "|" } })
  bar.add("left", function() return { ui.span("low") }, 10 end, { index = 1 })
  local node = statusline(context())
  t.eq("low|界界界", draw(node, 10))
  t.eq("界界界", draw(node, 8))
  t.eq("界", draw(node, 4))
  show = false
  t.eq("low", draw(node, 4))
  bar.register("custom", function() return { ui.span("new") } end)
  bar.add("right", bar.components.mode)
  local text = draw(statusline(context()), 40)
  assert(text:find("low|new") and text:find("NORMAL"))
  bar.setup({ left = { "mode" }, right = { "custom" }, separators = { left = "›", right = "‹" } })
  local edges = draw(statusline(context()), 40)
  assert(edges:find("NORMAL ›") and edges:find("‹ new"), edges)
  t.eq(40, naive.str.width(edges))
  bar.setup({ left = { "mode" }, center = {}, right = { "custom" }, separators = { right = "‹" } })
  node = statusline(context())
  t.eq(" NORMAL " .. string.rep(" ", 66) .. "‹ new ", draw(node, 80))
  t.eq(" NORMAL  ‹ new ", draw(node, 15))
  bar.setup({ separators = "none" })
  assert(draw(statusline(context()), 60):find("NORMAL"))
end)

t.it("keeps the mode, remote computer and request as details yield", function()
  local ctx = context()
  ctx.session.host, ctx.session.cwd = "studio", "/work/very/long/directory/界界/app"
  ctx.sessions[2] = { status = "needs_input" }
  ctx.sessions[3] = { busy = true, status = "working" }
  ctx.session.context = { used = 81, limit = 100 }
  ctx.terminals = { { id = 7, host = "lab", cwd = "/shell" } }
  naive.g.statusline_git = false
  local notice, panel
  naive.notice = function() return notice end
  naive.panels.current = function() return panel end
  local node = statusline(ctx)
  for _, width in ipairs({ 120, 80, 60, 40 }) do
    local text = draw(node, width)
    assert(text:find("NORMAL") and text:find("@studio") and text:find("1 awaiting input"), text)
    if width == 120 then assert(text:find("1 running") and text:find("ctx 81%%") and text:find("Terminals")) end
    if width == 60 then assert(not text:find("running") and text:find("…")) end
    if width == 40 then assert(not text:find("Done")) end
  end
  for width = 1, 120 do draw(node, width) end
  notice = "Confirm?"
  local text = draw(node, 40)
  assert(text:find("@studio") and text:find("1 pending") and text:find("Confirm") and not text:find("app"), text)
  naive.mode = function() return "terminal" end
  text = draw(node, 40)
  assert(text:find("TERMINAL") and text:find("@studio") and text:find("1 pending") and text:find("Conf"), text)
  notice, panel = nil, { title = "Inspector" }
  assert(draw(node, 120):find("Inspector"))
  panel = { title = "Terminal", terminal_id = 7 }
  text = draw(node, 120)
  assert(text:find("@lab") and text:find("/shell") and not text:find("@studio"))
  ctx.session.busy = true
  assert(draw(node, 120):find("Agent working"))
  ctx.session.status = "needs_input"
  assert(draw(node, 120):find("Agent awaiting input"))
end)

t.it("puts Git next to the mode, activity on the right and the agent in the composer", function()
  naive.g.statusline_git = false
  local session = {
    id = 1, active = true, status = "working", provider = "codex", ready = true,
    links = { ["https://github.com/example/repo/pull/123"] = "open" }, requests = {},
    options = {
      { id = "model", label = "Large" }, { id = "reasoning", label = "High" },
      { id = "permissions", label = "Workspace" },
    },
  }
  local ctx = {
    active = 1, session = session, sessions = { session, { busy = true, status = "working" } },
    terminals = {}, width = 120, height = 24,
  }
  local function layout()
    return draw(statusline(ctx), ctx.width)
  end
  local text, spans = layout()
  t.eq(" NORMAL ", spans[1].text)
  assert(text:find("#123 open ") and text:find("● Working · ↗ 1 running"))
  naive.g.statusline_icons = false
  assert(not layout():find(""))
  session.links = {}
  assert(not layout():find("#123"))
  session.conversation_provider, session.status = "claude", "sending"
  assert(layout():find("◌ Sending · ↗ 1 running"))

  local pickers = require("naive.pickers")
  local opened = {}
  pickers.agent = function() opened[#opened + 1] = "agent" end
  pickers.options = function(id) opened[#opened + 1] = id end
  package.loaded["naive.components.composer"] = nil
  local function footer(width)
    local text = ""
    for _, span in ipairs(require("naive.components.composer")(ctx)[1][2].text(width)[1]) do
      text = text .. span.text
      if span.on_click then span.on_click() end
    end
    return text:gsub("^ +", "")
  end
  t.eq("Codex · Large · High · Workspace", footer(60))
  t.eq({ "agent", "model", "reasoning", "permissions" }, opened)
  t.eq("High · Workspace", footer(20))
  session.active, opened = false, {}
  footer(60)
  t.eq({}, opened)
end)

t.it("ignores late Git output and counts only numeric unstaged changes", function()
  local segment = require("naive.components.status_git")
  local function git(cwd, host)
    local value = t.host.track(true, segment, cwd, host)
    t.host.state.finish_demands()
    return value
  end
  local timers, calls, redraws = {}, {}, 0
  naive.ui.redraw = function() redraws = redraws + 1 end
  naive.defer = function(ms, callback) timers[ms] = callback end
  naive.system = function(command, opts)
    return naive.task.wait(function(done)
      calls[#calls + 1] = { cmd = command[2], cwd = opts.cwd, done = done }
    end)
  end
  git("/old")
  timers[0]()
  git("/new")
  timers[0]()
  calls[1].done({ code = 0, stdout = "stale\n" })
  t.eq(2, #calls)
  calls[2].done({ code = 0, stdout = "feature\n" })
  t.eq("diff", calls[3].cmd)
  t.eq("/new", calls[3].cwd)
  t.eq(0, redraws)
  calls[3].done({ code = 0, stdout = "4\t1\ta\n-\t-\tb\n3\t5\tc\n" })
  t.eq(1, redraws)
  timers[0] = nil
  local repo = git("/new")
  t.eq(nil, timers[0])
  t.eq({ "feature", 7, 6 }, { repo.branch, repo.added, repo.removed })
  t.eq("for-each-ref", calls[4].cmd)
  calls[4].done({ code = 0, stdout = "refs/remotes/origin/main\n" })
  t.eq("rev-list", calls[5].cmd)
  calls[5].done({ code = 0, stdout = "2\n" })
  t.eq(2, git("/new").ahead)
  t.eq(2, redraws)

  timers[5000]()
  calls[6].done({ code = 0, stdout = "feature\n" })
  calls[7].done({ code = 0, stdout = "7\t6\ta\n" })
  calls[8].done({ code = 0, stdout = "refs/remotes/origin/main\n" })
  calls[9].done({ code = 0, stdout = "2\n" })
  t.eq(2, redraws)

  local function refresh()
    timers[5000]()
    return #calls
  end
  calls[refresh()].done({ code = 0, stdout = "feature\n" })
  calls[#calls].done({ code = 0, stdout = "" })
  t.eq(2, git("/new").ahead)
  local count = #calls
  calls[count].done({ code = 0, stdout = "" })
  t.eq({ nil, count }, { git("/new").ahead, #calls })
  calls[refresh()].done({ code = 128 })
  t.eq(nil, git("/new").branch)
  local last = #calls
  t.eq({}, git(nil))
  timers[0]()
  t.eq(last, #calls)
  timers[30000]()
  t.eq(last, #calls)
end)

local function mock_git()
  package.loaded["naive.components.status_git"] = function()
    return { branch = "feature", added = 42, removed = 7, ahead = 2 }
  end
  package.loaded["naive.statusline"] = nil
  naive.g.statusline_icons = false
  return require("naive.statusline")
end

t.it("shows unpushed commits and context use while they fit", function()
  local git = mock_git()
  local ctx = context()
  ctx.session.context = { used = 84000, limit = 200000 }
  local function check(label, style)
    local text, spans = draw(git.render(ctx), 120)
    assert(text:find("⎇ feature +42 -7 ↑2", 1, true) and text:find("✓ Done"))
    t.eq(label, spans[#spans - 1].text)
    t.eq(style, spans[#spans - 1].style)
  end
  check("ctx 42%", "muted")
  ctx.session.context.used = 160000
  check("ctx 80%", "warning")
  assert(not draw(git.render(ctx, "workspace"), 120):find("ctx"))
  git.setup({ left = { "git" }, center = {}, right = {} })
  local node = git.render(ctx)
  t.eq(" ⎇ feature ↑2 ", draw(node, 14))
  t.eq(" ⎇ feature ", draw(node, 11))
  t.eq("", draw(node, 10))
end)

t.it("lists clickable PR numbers once per status and keeps open numbers when space runs out", function()
  local git = mock_git()
  git.setup({ left = { "prs" }, center = {}, right = {} })
  local ctx = context()
  local url = "https://github.com/demo/app/pull/"
  ctx.session.links = {
    [url .. "361"] = "open", [url .. "372"] = "open", [url .. "400"] = "merged",
    [url .. "421"] = "merged", [url .. "422"] = "merged",
  }
  local opened = {}
  local opener <close> = t.stub(require("naive.links"), {
    open = function(link) table.insert(opened, link) end,
  })
  local node = git.render(ctx)
  local text, spans = draw(node, 80)
  t.eq(" #361, #372 open · #400, #421, #422 merged ", text)
  for _, span in ipairs(spans) do if span.on_click then span.on_click() end end
  t.eq({ url .. "361", url .. "372", url .. "400", url .. "421", url .. "422" }, opened)
  t.eq(" #361, #372 open · 3 merged ", draw(node, 32))
  t.eq(" #361, #372 open +3 ", draw(node, 21))
  t.eq(" #361 open +4 ", draw(node, 15))
end)

t.it("colors PR numbers and collapsed groups by status", function()
  local git = mock_git()
  git.setup({ left = { "prs" }, center = {}, right = {} })
  local ctx = context()
  local url = "https://github.com/demo/app/pull/"
  ctx.session.links = {}
  for i, state in ipairs({ "open", "open", "linked", "merged", "merged", "closed", "closed" }) do
    ctx.session.links[url .. i] = state
  end
  local node = git.render(ctx)
  local function styles(width)
    local _, spans = draw(node, width)
    local result = {}
    for _, span in ipairs(spans) do
      if span.on_click then result[span.text] = span.style end
    end
    return result
  end
  t.eq({
    ["#1"] = "statusline.pr.open", ["#2 open"] = "statusline.pr.open", ["#3 linked"] = "statusline.pr.linked",
    ["#4"] = "statusline.pr.merged", ["#5 merged"] = "statusline.pr.merged", ["#6"] = "statusline.pr.closed", ["#7 closed"] = "statusline.pr.closed",
  }, styles(80))
  t.eq({
    ["#1"] = "statusline.pr.open", ["#2 open"] = "statusline.pr.open", ["#3 linked"] = "statusline.pr.linked",
    ["2 merged"] = "statusline.pr.merged", ["2 closed"] = "statusline.pr.closed",
  }, styles(52))
  t.eq({ ["#1 open"] = "statusline.pr.open", [" +6"] = "statusline.pr.more" }, styles(14))
end)

t.it("groups linked PRs by status and opens the chosen link at either width", function()
  local git = mock_git()
  git.setup({ left = { "prs" }, center = {}, right = {} })
  local ctx = context()
  local url = "https://github.com/demo/app/pull/"
  local links = { [url .. "1"] = "open", [url .. "2"] = "open", [url .. "3"] = "unlinked" }
  for i = 100, 349 do links[url .. i] = "merged" end
  ctx.session.links = links
  local conflicts <close> = t.stub(require("naive.github").conflicts, {
    get = function(key) return key == url .. "2" end,
  })
  local opened, choices, format, choose
  local opener <close> = t.stub(require("naive.links"), { open = function(link) opened = link end })
  local picker <close> = t.stub(naive.ui, {
    select = function(items, opts, done) choices, format, choose = items, opts.format_item, done end,
  })
  local node = git.render(ctx)
  local text, spans = draw(node, 80)
  t.eq(" #2 conflicts · #1 open · 250 merged ", text)
  t.eq("statusline.pr.conflicts", spans[2].style)
  spans[6].on_click()
  t.eq(250, #choices)
  choose(nil)
  t.eq(nil, opened)
  spans[6].on_click()
  t.eq("#349 merged  demo/app", format(choices[250]))
  choose(choices[250])
  t.eq(url .. "349", opened)
  local compact, small = draw(node, 10)
  t.eq(" #2 +251 ", compact)
  t.eq("statusline.pr.conflicts", small[2].style)
  small[3].on_click()
  t.eq(251, #choices)
  choose(choices[1])
  t.eq(url .. "1", opened)
end)

t.it("routes every visible action including each PR and Git statistic", function()
  local git = mock_git()
  local ctx = context()
  local url = "https://github.com/demo/app/pull/"
  ctx.session.links = { [url .. "3"] = "open", [url .. "1"] = "merged", [url .. "2"] = "unlinked" }
  ctx.terminals = { {} }
  ctx.sessions[2] = { status = "needs_input" }
  ctx.sessions[3] = { status = "working", busy = true }
  local opened = {}
  local function record(name) opened[#opened + 1] = name end
  require("naive.links").open = record
  require("naive.defaults.window_actions").diff_right = function() record("diff") end
  for _, name in ipairs({ "projects", "requests", "terminals", "sessions" }) do
    require("naive.pickers")[name] = function() record(name) end
  end
  local _, spans = draw(git.render(ctx), 180)
  for _, span in ipairs(spans) do if span.on_click then span.on_click() end end
  t.eq({ "diff", "diff", "diff", "diff", url .. "3", url .. "1", "projects", "requests", "terminals", "sessions", "sessions" }, opened)
  ctx.session.status = "needs_input"
  local activity = git.components.activity(ctx)
  activity[1].on_click()
  t.eq("requests", opened[#opened])
end)

t.it("releases mounted Git work on detach, narrow layouts and disable", function()
  local render = require("naive.components.statusline")
  local session = { id = 1, active = true, provider = "codex", status = "done", options = {}, links = {},
    cwd = "/tree", host = "studio", ready = true }
  local calls, stopped, load = 0, 0, nil
  local timer <close> = t.stub(naive, {
    defer = function(ms, fn) if ms == 0 then load = fn end end,
  })
  local host <close> = t.stub(naive.host, {
    system = function(_, opts)
      assert(opts.host == "studio" and opts.cwd == "/tree")
      calls = calls + 1
      return naive.task.wait(function() return function() stopped = stopped + 1 end end)
    end,
  })
  local function draw(width)
    load = nil
    t.host.track(true, render, {
      active = 1, session = session, sessions = { session }, terminals = {},
      width = width, height = 24,
    })
    t.host.state.finish_demands()
    if load then load() end
  end
  draw(120)
  draw(120)
  t.eq({1,0}, {calls,stopped})
  naive.workspace.attached:set(false)
  t.eq({1,1}, {calls,stopped})
  naive.workspace.attached:set(true)
  naive.workspace.focused:set(true)
  draw(45)
  t.eq({2,2}, {calls,stopped})
  draw(120)
  naive.g.statusline_git = false
  draw(120)
  t.eq({3,3}, {calls,stopped})
end)

t.it("keeps the terminal picker clickable at compact widths", function()
  local ctx = context()
  ctx.terminals = { {}, {} }
  bar.setup({ left = { "terminals" }, center = {}, right = {} })
  local node = statusline(ctx)
  for width, label in pairs({ [8] = ">_ 2", [30] = "Terminals · 2" }) do
    local text, spans = draw(node, width)
    assert(text:find(label, 1, true), text)
    local click
    for _, span in ipairs(spans) do click = click or span.on_click end
    t.eq(require("naive.pickers").terminals, click)
  end
end)
