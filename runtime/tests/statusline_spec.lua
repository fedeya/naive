local t = require("test")
local statusline = require("naive.components.statusline")
local ui = require("naive.ui")

t.it("puts Git next to the mode, activity on the right and the agent in the composer", function()
  naive.g.statusline_git = false
  local session = {
    id = 1, active = true, status = "working", provider = "codex", ready = true, cwd = "/work/app",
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
    local parts = {}
    for i, node in ipairs(statusline(ctx)) do
      local text = ""
      for _, span in ipairs(node.text[1]) do text = text .. span.text end
      -- Only the filler stretches.
      t.eq(node.key ~= "status-fill" and naive.str.width(text) or nil, node.width)
      parts[i] = { node.key, node.text[1].background, text }
    end
    return parts
  end
  local mode = { "status-mode", "statusline.mode.normal", "  NORMAL  " }
  local links = { "status-left", "statusline.git", "  #123 open  " }
  local path, fill = { "status-center", "panel", "  /work/app" }, { "status-fill", "panel", "" }
  local activity = { "status-right", "panel", "  ● Working · ↗ 1 running  " }
  t.eq({ mode, links, { "status-edge", "panel", "\u{e0bc}" }, path, fill, activity }, layout())
  naive.g.statusline_icons = false
  t.eq({ mode, links, path, fill, activity }, layout())
  session.links = {}
  t.eq({ mode, path, fill, activity }, layout())
  -- The sides leave room for the path, so a narrow row drops the other sessions first.
  ctx.width = 45
  t.eq({ mode, path, fill, { "status-right", "panel", " ● Working " } }, layout())

  local pickers = require("naive.pickers")
  local opened = {}
  pickers.agent = function() opened[#opened + 1] = "agent" end
  pickers.options = function(id) opened[#opened + 1] = id end
  package.loaded["naive.components.composer"] = nil
  local function footer(width)
    local text = ""
    for _, span in ipairs(require("naive.components.composer")(ctx).footer(width).right) do
      text = text .. span.text
      if span.on_click then span.on_click() end
    end
    return text
  end
  t.eq("Codex · Large · High · Workspace", footer(60))
  t.eq({ "agent", "model", "reasoning", "permissions" }, opened)
  t.eq("High · Workspace", footer(20))
  -- The pickers act on the focused session, so another split only takes focus.
  session.active, opened = false, {}
  footer(60)
  t.eq({}, opened)
end)

t.it("draws the mode, the project, notices and what waits elsewhere from the render context", function()
  naive.g.statusline_git, naive.g.statusline_icons = false, false
  local pickers = require("naive.pickers")
  local picked = 0
  pickers.projects = function() picked = picked + 1 end
  local session = {
    id = 1, active = true, status = "done", provider = "codex", ready = true, cwd = "/work/app",
    links = {}, requests = {}, options = {},
  }
  local ctx = {
    active = 1, session = session, terminals = { {}, {} }, width = 120, height = 24, mode = "visual_block",
    sessions = { session, { status = "needs_input" }, { status = "needs_input" } },
    focus = { title = "Bookmarks" },
  }
  local function row(opts)
    local found = {}
    for _, node in ipairs(statusline(ctx, opts)) do
      local text = ""
      for _, span in ipairs(node.text[1]) do
        text = text .. span.text
        if node.key == "status-center" and span.on_click then span.on_click() end
      end
      found[node.key] = { text, node.text[1].background }
    end
    return found
  end
  local bar = row()
  t.eq({ " V-BLOCK  ", "statusline.mode.visual" }, bar["status-mode"])
  t.eq({ "  /work/app", "panel" }, bar["status-center"])
  t.eq(1, picked)
  t.eq("  2 awaiting input · Terminals · 2 · ✓ Done · Bookmarks  ", bar["status-right"][1])
  -- A header already shows the project.
  t.eq(nil, row({ header = true })["status-center"])
  -- A terminal tab shows what the agent does in place of the session's status.
  session.busy = true
  t.eq("  2 awaiting input · Agent working · Terminals · 2 · Bookmarks  ", row({ scope = "workspace" })["status-right"][1])
  session.busy = nil

  -- A notice takes the place of the path and of the details that can wait.
  ctx.mode, ctx.notice, ctx.focus.title = "replace", "Saved\nto disk", "Prompt"
  bar = row()
  t.eq({ " REPLACE  ", "statusline.mode.insert" }, bar["status-mode"])
  t.eq("  Saved to disk", bar["status-center"][1])
  t.eq("  2 awaiting input · ✓ Done  ", bar["status-right"][1])
  ctx.notice = ("long "):rep(40)
  bar = row()
  t.eq(120, naive.str.width(bar["status-mode"][1] .. bar["status-center"][1] .. bar["status-right"][1]))
  assert(bar["status-center"][1]:find("…$"), bar["status-center"][1])

  -- A narrow row shortens the count and keeps the end of the directory.
  ctx.notice, ctx.width, session.cwd = nil, 34, "/a/long/way/down/to/the/project/directory"
  bar = row()
  t.eq(" 2 pending ", bar["status-right"][1])
  t.eq("  …/directory", bar["status-center"][1])
  t.eq(34, naive.str.width(bar["status-mode"][1] .. bar["status-center"][1] .. bar["status-right"][1]))

  -- Without a session the row still shows the mode and where the user is.
  ctx.session, ctx.active, ctx.mode, ctx.sessions, ctx.terminals, ctx.width = nil, nil, nil, {}, {}, 80
  bar = row()
  t.eq({ "  NORMAL  ", "statusline.mode.normal" }, bar["status-mode"])
  t.eq("  Home", bar["status-center"][1])
  t.eq(nil, bar["status-right"])

  local home = assert(os.getenv("HOME"))
  local conversation = require("naive.conversation")
  t.eq({ "~", "~/pro/app", home .. "-old/app" }, {
    conversation.path(home), conversation.path(home .. "/pro/app"), conversation.path(home .. "-old/app"),
  })
  -- The badge inverts the mode color on the base, and follows overrides of either.
  local paint, base, normal = ui.highlight.get("statusline.mode.normal"), ui.highlight.get("base"), ui.highlight.get("normal")
  t.eq({ base.bg, normal.fg, true }, { paint.fg, paint.bg, paint.bold })
end)

t.it("ignores late Git output and counts only numeric unstaged changes", function()
  local git = require("naive.components.status_git")
  local timers, calls = {}, {}
  naive.defer = function(ms, callback) timers[ms] = callback end
  naive.system = function(command, opts, callback)
    calls[#calls + 1] = { cmd = command[2], cwd = opts.cwd, done = callback }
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
  calls[3].done({ code = 0, stdout = "4\t1\ta\n-\t-\tb\n3\t5\tc\n" })
  local repo = git("/new")
  t.eq({ "feature", 7, 6 }, { repo.branch, repo.added, repo.removed })
  t.eq("for-each-ref", calls[4].cmd)
  calls[4].done({ code = 0, stdout = "refs/remotes/origin/main\n" })
  t.eq("rev-list", calls[5].cmd)
  calls[5].done({ code = 0, stdout = "2\n" })
  t.eq(2, git("/new").ahead)

  -- Without remotes there is nothing to push, and a failure clears the segment.
  local function refresh()
    timers[5000]()
    git("/new")
    timers[0]()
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
end)

t.it("shows unpushed commits and context use while they fit", function()
  package.loaded["naive.components.status_git"] = function()
    return { branch = "feature", added = 42, removed = 7, ahead = 2 }
  end
  package.loaded["naive.components.statusline"] = nil
  local render = require("naive.components.statusline")
  naive.g.statusline_icons = false
  local session = {
    id = 1, active = true, provider = "codex", status = "done", options = {}, links = {}, ready = true,
    cwd = "/work/app", context = { used = 84000, limit = 200000 },
  }
  local function sections(width, scope)
    local found = {}
    for _, node in ipairs(render({
      active = 1, session = session, sessions = { session }, terminals = {},
      width = width, height = 24,
    }, { scope = scope })) do
      if node.text then
        local text, style = "", nil
        for _, span in ipairs(node.text[1]) do
          text = text .. span.text
          if span.text:find("^ctx") then style = span.style end
        end
        found[node.key] = { text, style }
      end
    end
    return found
  end
  local wide = sections(120)
  t.eq({ "  ⎇ feature +42 -7 ↑2  " }, wide["status-left"])
  t.eq({ "  ✓ Done · ctx 42%  ", "muted" }, wide["status-right"])
  -- The unpushed commits outlast the line counts.
  t.eq({ " ⎇ feature ↑2 " }, sections(56)["status-left"])
  session.context.used = 160000
  t.eq({ "  ✓ Done · ctx 80%  ", "warning" }, sections(120)["status-right"])
  t.eq(nil, sections(120, "workspace")["status-right"])
end)

t.it("opens each tracked PR from its own status span", function()
  naive.g.statusline_git = false
  local url = "https://github.com/demo/app/pull/"
  local session = {
    id = 1, active = true, provider = "codex", status = "done", options = {}, cwd = "/work/app",
    links = { [url .. "3"] = "open", [url .. "1"] = "merged", [url .. "2"] = "unlinked" },
  }
  local bar = statusline({
    active = 1, session = session, sessions = { session }, terminals = {},
    width = 120, height = 24,
  })
  local opened = {}
  require("naive.links").open = function(link) opened[#opened + 1] = link end
  for _, span in ipairs(bar[2].text[1]) do
    if span.on_click then span.on_click() end
  end
  t.eq({ url .. "1", url .. "3" }, opened)
end)
