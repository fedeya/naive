local t = require("test")
local statusline = require("naive.components.statusline")
local composer = require("naive.components.composer")

t.it("moves model controls between the status line and composer without hiding permissions", function()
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
    terminals = {}, surfaces = { statusline = 1 }, width = 120, height = 24,
  }
  local bar = statusline(ctx)
  local selected
  require("naive.pickers").options = function(id) selected = id end
  local function section(index, key, background)
    local node = bar[index]
    t.eq(key, node.key)
    t.eq(background, node.text[1].background)
    local text = ""
    for _, span in ipairs(node.text[1]) do
      text = text .. span.text
      if span.text == "Large" then span.on_click() end
    end
    t.eq(naive.str.width(text), node.width)
    return text
  end
  t.eq("  #123 open  ", section(2, "status-git", "statusline.git"))
  t.eq("  ● Working · ↗ 1 running  ", section(3, "status-activity", "panel"))
  t.eq("  Codex  Large  High  ", section(4, "status-agent", "statusline.agent"))
  t.eq("model", selected)
  local footer = composer(ctx, bar).footer(60)
  t.eq(1, #footer.right)
  t.eq("Workspace", footer.right[1].text)
  naive.g.statusline_icons = false
  bar = statusline(ctx)
  t.eq("  #123 open  ", section(2, "status-git", "statusline.git"))
  t.eq("  ● Working · ↗ 1 running  ", section(3, "status-activity", "panel"))
  ctx.width = 45
  bar = statusline(ctx)
  t.eq("surface", bar.kind)
  t.eq("Codex", composer(ctx, bar).footer(40).right[1].text)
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
  timers[5000]()
  git("/new")
  timers[0]()
  calls[4].done({ code = 128 })
  t.eq(nil, git("/new").branch)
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
