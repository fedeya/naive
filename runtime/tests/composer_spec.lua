local t = require("test")

naive.commands.add("greet", function() naive.notify("hello") end)
naive.commands.add("broken", function() error("command failed") end)
naive.commands.add("s", function() end)

local function completions(app, text)
  local original = text
  if text then app:draft(text) end
  app:insert()
  app:panes(100, 24)
  local floats = app:passive_floats(100, 24)
  local menu = floats[1]
  if not menu or #menu.clickable == 0 then
    app:normal()
    return {}
  end
  local saved = original or app:draft_text()
  local count = menu.rows[#menu.rows]:match("^%s*%d+/(%d+)")
  local total = tonumber(count) or #menu.rows
  local results = {}
  for i = 1, total do
    app:draft(saved)
    app:insert()
    app:panes(100, 24)
    app:passive_floats(100, 24)
    for _ = 2, i do
      app:input_key("<Down>")
      app:panes(100, 24)
      app:passive_floats(100, 24)
    end
    app:input_key("<Tab>")
    results[i] = app:draft_text()
  end
  app:draft(saved)
  app:normal()
  return results
end

t.describe("Slash commands", function()
  t.it("suggests side questions first and prefers exact command names", function(app)
    app:open("/work")
    t.eq("/side ", completions(app, "/")[1])
    t.eq("/s", completions(app, "/s")[1])
    t.eq({ "/side " }, completions(app, "/si"))
    t.eq({ "/greet" }, completions(app, "/gre"))
    for _, text in ipairs { "/side question", "see /si", "/tmp/file", "/sideways", "/si\nmore" } do
      t.eq({}, completions(app, text))
    end
  end)

  t.it("clears the draft after a registered command succeeds", function(app)
    app:open("/work")
    app:draft("/greet")
    app:submit()
    t.eq("hello", app:notice())
    t.eq(false, app:current().has_draft)
  end)

  t.it("preserves the draft when the command fails", function(app)
    app:open("/work")
    app:draft("/broken")
    local ok, err = pcall(function() app:submit() end)
    assert(not ok and tostring(err):find("command failed"), tostring(err))
    t.eq("/broken", app:current().preview)
  end)

  t.it("completes settings and applies verbosity without an agent catalog", function(app)
    app:open("/work")
    t.eq("/set ", completions(app, "/set")[1])
    app:submit()
    t.eq({ "/set verbosity=", "/set conceallevel=", "/set concealcursor=" }, completions(app))
    t.eq({ "/set verbosity=compact" }, completions(app, "/set verbosity=c"))
    app:draft("/set verbosity=compact")
    app:submit()
    t.eq(naive.transcript.views.compact, naive.transcript.render)
    t.eq(false, app:current().has_draft)
  end)
end)

t.describe("Chat references", function()
  t.it("offers sources at word boundaries and preserves multiline drafts", function(app)
    app:open("/work")
    t.eq({ "See #pr:", "See #issue:" }, completions(app, "See #"))
    t.eq({ "See\n\t#pr:" }, completions(app, "See\n\t#p"))
    for _, text in ipairs { "repo#pr:", "#123", "##", "#pr:1 next", "#other:" } do
      t.eq({}, completions(app, text))
    end
    naive.g.github = false
    t.eq({}, completions(app, "#pr"))
  end)

  t.it("lets a plugin provide its own references independently of GitHub", function(app)
    app:open("/work")
    naive.g.github = false
    table.insert(require("naive.references").sources, {
      name = "doc", detail = "Docs",
      items = function(session)
        return { { label = "guide", detail = "Quick start", text = session.root .. "/guide.md" } }
      end,
    })
    t.eq({ "Read #doc:" }, completions(app, "Read #"))
    t.eq({ "Read /work/guide.md " }, completions(app, "Read #doc:quick"))
  end)

  t.it("filters a single request by number and literal title, preferring exact numbers", function(app)
    app:open("/work")
    naive.sessions.list = t.session_list({ assert(app:current()) })
    naive.g.statusline_git = false
    local pending = {}
    local finish, count
    naive.defer = function(ms, fn) if ms == 0 then pending[#pending + 1] = fn end end
    os.getenv = function() return nil end
    naive.system = function(argv, opts, done)
      t.eq("git", argv[1])
      t.eq("/work", opts.cwd)
      done({ code = 0, stdout = "remote.origin.url https://github.com/a/b.git" })
    end
    require("naive.github.api").references = function(repo, kind, done)
      t.eq("pr", kind)
      t.eq("a/b", repo)
      count = (count or 0) + 1
      finish = done
    end
    t.eq({}, completions(app, "See #pr:"))
    for _, fn in ipairs(pending) do fn() end
    t.eq({}, completions(app, "See #pr:2"))
    local url = "https://github.com/a/b/pull/"
    finish({ { number = 23, title = "Fix [UI]", url = url .. "23" }, { number = 2, title = "Build", url = url .. "2" } })
    t.eq({ "See " .. url .. "2 ", "See " .. url .. "23 " }, completions(app, "See #pr:2"))
    t.eq({ "@codex Review\n" .. url .. "23 " }, completions(app, "@codex Review\n#pr:[ui"))
    t.eq({}, completions(app, "#pr:missing"))
    t.eq(1, count)
  end)

  t.it("keeps late results and failures scoped to the checkout", function()
    local complete = require("naive.references").complete
    local start, finish, retry
    naive.defer = function(ms, fn)
      if ms == 0 then start = fn elseif ms == 10000 then retry = fn end
    end
    naive.system = function(_, opts, done)
      local repo = opts.cwd == "/a" and "a/b" or "b/c"
      done({ code = 0, stdout = "remote.origin.url https://github.com/" .. repo })
    end
    require("naive.github.api").references = function(_, kind, done)
      t.eq("issue", kind)
      finish = done
    end
    local session = { cwd = "/a", ready = true }
    complete("#issue:", session)
    start()
    local late = finish
    session.cwd = "/b"
    complete("#issue:", session)
    start()
    finish(nil, "Access denied")
    late({ { number = 1, title = "Old", url = "https://github.com/a/b/issues/1" } })
    local items, hint = complete("#issue:", session)
    t.eq({}, items)
    assert(hint:find("failed"))
    retry()
    complete("#issue:", session)
    start()
    finish({ { number = 3, title = "New", url = "https://github.com/b/c/issues/3" } })
    t.eq("https://github.com/b/c/issues/3 ", complete("#issue:", session)[1].text)
  end)
end)

t.describe("Agent mentions", function()
  t.it("offers registered agents at each word boundary", function(app)
    app:open("/work")
    t.eq({ "@antigravity ", "@claude ", "@codex ", "@opencode " }, completions(app, "@"))
    t.eq({ "@claude " }, completions(app, "@cl"))
    t.eq({ "@codex " }, completions(app, "@co"))
    t.eq({ "Ask @claude " }, completions(app, "Ask @cl"))
    t.eq({ "@claude Ask @codex " }, completions(app, "@claude Ask @co"))
    t.eq({ "See @codex\n@claude " }, completions(app, "See @codex\n@cl"))
    for _, text in ipairs { "@claude Review this", "me@co", "/deleg" } do
      t.eq({}, completions(app, text))
    end
  end)

  t.it("searches loaded models by name or ID and narrows by provider", function(app)
    app:open("/work")
    local options = naive.sessions.options
    local catalogs = {
      claude = { { id = "opus", label = "Opus" } },
      opencode = {
        { id = "current", label = "Current model" },
        { id = "anthropic/claude-opus:latest", label = "Opus" },
      },
      codex = { { id = "gpt-astra", label = "Custom" } },
    }
    naive.sessions.options = function(agent)
      local choices = catalogs[agent]
      return choices and { { id = "model", choices = choices } } or {}
    end
    local claude = "@[Opus](model:claude:opus) "
    local open = "@[Opus](model:opencode:anthropic/claude-opus:latest) "
    t.eq({ "@antigravity ", "@claude ", "@codex ", "@opencode " }, completions(app, "@"))
    t.eq({}, completions(app, "@current"))
    t.eq({ claude, open }, completions(app, "@OPUS"))
    t.eq({ "Ask " .. open }, completions(app, "Ask @opus:OpenCode"))
    t.eq({ open }, completions(app, "@opus:latest"))
    t.eq({}, completions(app, "@opus:codex"))
    t.eq({ "@[Custom](model:codex:gpt-astra) " }, completions(app, "@astra"))
    t.eq({ "@[Custom](model:codex:gpt-astra) " }, completions(app, "@cust"))
    t.eq({}, completions(app, "/spawn opus"))
    naive.sessions.options = options
  end)

  t.it("leaves ordinary mentions and email addresses in the main chat", function()
    local side = require("naive.side")
    for _, text in ipairs { "@codex", "@claude Review", "Ask @codex", "me@claude", "@somebody review", "@codex-ish test" } do
      t.eq(false, side.submit(1, text))
    end
  end)
end)

t.describe("Background tasks", function()
  t.it("completes the command, then the agent, then references in the task", function(app)
    app:open("/work")
    t.eq({ "/spawn " }, completions(app, "/spa"))
    t.eq({ "/spawn antigravity ", "/spawn claude ", "/spawn codex ", "/spawn opencode " }, completions(app, "/spawn "))
    t.eq({ "/spawn codex " }, completions(app, "/spawn co"))
    t.eq({}, completions(app, "/spawn codex Review"))
    t.eq({ "/spawn codex Ask @claude " }, completions(app, "/spawn codex Ask @cl"))
    t.eq({ "/spawn codex Read #pr:" }, completions(app, "/spawn codex Read #p"))
    t.eq(false, require("naive.side").submit(1, "/spawned test"))
    local options = naive.sessions.options
    naive.sessions.options = function()
      return {
        {
          id = "model",
          choices = {
            { id = "current", label = "Current model" },
            { id = "gpt", label = "GPT" },
            { id = "mini", label = "Mini" },
          },
        },
      }
    end
    t.eq({ "/spawn codex:gpt ", "/spawn codex:mini " }, completions(app, "/spawn codex:"))
    t.eq({ "/spawn codex:mini " }, completions(app, "/spawn codex:MI"))
    t.eq({}, completions(app, "/spawn codex:curr"))
    naive.sessions.options = options
  end)

  t.it("preserves incomplete or invalid tasks without submitting them", function(app)
    app:open("/work")
    for text, notice in pairs({
      ["/spawn"] = "Usage: /spawn <agent[:model]> <task>",
      ["/spawn codex"] = "Add a task after codex",
      ["/spawn unknown Review"] = "Unknown agent: unknown",
      ["/spawn codex:other Review"] = "Unknown model for codex: other",
    }) do
      app:draft(text)
      app:submit()
      t.eq(notice, app:notice())
      t.eq(text, app:current().preview)
      t.eq(false, app:current().busy)
      t.eq({ 1 }, t.sessions(app))
    end
  end)
end)

t.describe("Session mentions", function()
  t.it("completes other sessions by project when MCP is enabled", function(app)
    app:open("/work/alpha")
    app:turn("What changed?", "The picker")
    local source = app:current()
    app:open("/work/beta")
    local ref = "@[" .. require("naive.conversation").title(source) .. "](session:" .. source.uuid .. ")"
    t.eq({ "Compare " .. ref .. " " }, completions(app, "Compare @ALPHA"))
    t.eq({}, completions(app, "Compare @beta"))
    naive.g.mcp = false
    t.eq({}, completions(app, "Compare @alpha"))
  end)
end)

naive.keymap.set("n", "Zr", function()
  naive.sessions.edit()
  naive.sessions.set_draft(1, "revised")
end)

t.it("edits and replaces the draft in one action", function(app)
  app:open("/work")
  app:normal()
  app:feed("Zr")
  t.eq("revised", app:draft_text())
end)
