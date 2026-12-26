local t = require("test")
local statusline = require("naive.components.statusline")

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
    terminals = {}, surfaces = { mode = 1, statusline = 2 }, width = 120, height = 24,
  }
  local function layout()
    local parts = {}
    for i, node in ipairs(statusline(ctx)) do
      if node.kind == "surface" then
        parts[i] = node.id
      else
        local text = ""
        for _, span in ipairs(node.text[1]) do text = text .. span.text end
        t.eq(naive.str.width(text), node.width)
        parts[i] = { node.key, node.text[1].background, text }
      end
    end
    return parts
  end
  local links = { "status-git", "statusline.git", "  #123 open  " }
  local activity = { "status-activity", "panel", "  ● Working · ↗ 1 running  " }
  t.eq({ 1, links, { "status-edge", "panel", "\u{e0bc}" }, 2, activity }, layout())
  naive.g.statusline_icons = false
  t.eq({ 1, links, 2, activity }, layout())
  session.links = {}
  t.eq({ 2, activity }, layout())
  session.conversation_provider, session.status = "claude", "sending"
  t.eq("  ◌ Handing off · ↗ 1 running  ", layout()[2][3])
  ctx.width = 45
  t.eq("surface", statusline(ctx).kind)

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

t.it("ignores late Git output and counts only numeric unstaged changes", function()
  local git = require("naive.components.status_git")
  local timers, calls, redraws = {}, {}, 0
  naive.ui.redraw = function() redraws = redraws + 1 end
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
  t.eq(0, redraws) -- Launches, stale output and the branch lookup are quiet.
  calls[3].done({ code = 0, stdout = "4\t1\ta\n-\t-\tb\n3\t5\tc\n" })
  t.eq(1, redraws)
  local repo = git("/new")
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
  t.eq(2, redraws) -- An unchanged poll needs no frame.

  -- Without remotes there is nothing to push, and a failure clears the segment.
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
  git(nil)
  local last = #calls
  timers[30000]()
  t.eq(last, #calls)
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
    context = { used = 84000, limit = 200000 },
  }
  local function sections(width, scope)
    local found = {}
    for _, node in ipairs(render({
      active = 1, session = session, sessions = { session }, terminals = {},
      surfaces = { mode = 1, statusline = 2 }, width = width, height = 24,
    }, scope)) do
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
  t.eq({ "  ⎇ feature +42 -7 ↑2  " }, wide["status-git"])
  t.eq({ "  ✓ Done · ctx 42%  ", "muted" }, wide["status-activity"])
  -- The unpushed commits outlast the line counts.
  t.eq({ " ⎇ feature ↑2 " }, sections(56)["status-git"])
  session.context.used = 160000
  t.eq({ "  ✓ Done · ctx 80%  ", "warning" }, sections(120)["status-activity"])
  t.eq(nil, sections(120, "workspace")["status-activity"])
end)

t.it("opens each tracked PR from its own status span", function()
  naive.g.statusline_git = false
  local url = "https://github.com/demo/app/pull/"
  local session = {
    id = 1, active = true, provider = "codex", status = "done", options = {},
    links = { [url .. "3"] = "open", [url .. "1"] = "merged", [url .. "2"] = "unlinked" },
  }
  local bar = statusline({
    active = 1, session = session, sessions = { session }, terminals = {},
    surfaces = { statusline = 1 }, width = 120, height = 24,
  })
  local opened = {}
  require("naive.links").open = function(link) opened[#opened + 1] = link end
  for _, span in ipairs(bar[2].text[1]) do
    if span.on_click then span.on_click() end
  end
  t.eq({ url .. "1", url .. "3" }, opened)
end)
