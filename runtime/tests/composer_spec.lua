local t = require("test")

naive.commands.add("greet", function() naive.notify("hello") end)
naive.commands.add("broken", function() error("command failed") end)
naive.commands.add("s", function() end)

local function completions(app, text)
  if text then app:draft(text) end
  for _, pane in ipairs(app:panes(100, 24)) do
    if pane.prompt then return pane.completions end
  end
  error("missing composer")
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
    t.eq({ "/set verbosity=" }, completions(app))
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
    naive.g.statusline_git = false
    local start, finish, count
    naive.defer = function(ms, fn) if ms == 0 then start = fn end end
    naive.system = function(argv, opts, done)
      t.eq("pr", argv[2])
      t.eq("/work", opts.cwd)
      count = (count or 0) + 1
      finish = done
    end
    t.eq({}, completions(app, "See #pr:"))
    start()
    t.eq({}, completions(app, "See #pr:2"))
    finish({ code = 0, stdout = [[
      [{"number":23,"title":"Fix [UI]","url":"https://github.com/a/b/pull/23"},
       {"number":2,"title":"Build","url":"https://github.com/a/b/pull/2"}]
    ]] })
    local url = "https://github.com/a/b/pull/"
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
    naive.system = function(argv, _, done)
      t.eq("issue", argv[2])
      finish = done
    end
    local session = { cwd = "/a", ready = true }
    complete("#issue:", session)
    start()
    local late = finish
    session.cwd = "/b"
    complete("#issue:", session)
    start()
    finish({ code = 1 })
    late({ code = 0, stdout = '[{"number":1,"title":"Old","url":"https://github.com/a/b/issues/1"}]' })
    local items, hint = complete("#issue:", session)
    t.eq({}, items)
    assert(hint:find("failed"))
    retry()
    complete("#issue:", session)
    start()
    finish({ code = 0, stdout = '[{"number":3,"title":"New","url":"https://github.com/b/c/issues/3"}]' })
    t.eq("https://github.com/b/c/issues/3 ", complete("#issue:", session)[1].text)
  end)
end)

t.describe("Agent mentions", function()
  t.it("offers registered agents only at the start of a draft", function(app)
    app:open("/work")
    t.eq({ "@claude ", "@codex ", "@opencode " }, completions(app, "@"))
    t.eq({ "@claude " }, completions(app, "@cl"))
    t.eq({ "@codex " }, completions(app, "@co"))
    for _, text in ipairs { "@claude Review this", "Ask @cl", "me@co", "/deleg" } do
      t.eq({}, completions(app, text))
    end
  end)

  t.it("leaves ordinary mentions and email addresses in the main chat", function()
    local side = require("naive.side")
    for _, text in ipairs { "Ask @codex", "me@claude", "@somebody review", "@codex-ish test" } do
      t.eq(false, side.submit(1, text))
    end
  end)

  t.it("keeps a bare agent mention until the user adds a task", function(app)
    app:open("/work")
    app:draft("@codex")
    app:submit()
    t.eq("Add a task after @codex", app:notice())
    t.eq("@codex", app:current().preview)
    t.eq(false, app:current().busy)
    t.eq({ 1 }, app:list_ids("sessions"))
  end)
end)
