local t = require("test")
local completion = require("naive.completion")

t.describe("Completion without an input", function()
  t.it("applies a literal trigger at a UTF-8 cursor without consuming the suffix", function()
    local prefix = "🍊\nLeé "
    local text = prefix .. "[[gu después"
    local engine = completion.new {
      sources = {
        {
          name = "wiki",
          trigger = "[[",
          complete = function(ctx)
            t.eq("gu", ctx.query)
            t.eq("/repo", ctx.cwd)
            return { { label = "Guía", insert = "[[Guía]]" } }
          end,
        },
      },
    }
    local result = engine:complete { text = text, cursor = #prefix + 4, cwd = "/repo" }
    t.eq({ start = #prefix, finish = #prefix + 4 }, result.range)
    t.eq("wiki", result.items[1].source)
    local updated, cursor = completion.apply(text, result.range, result.items[1])
    t.eq(prefix .. "[[Guía]] después", updated)
    t.eq(#(prefix .. "[[Guía]]"), cursor)
    t.eq(false, pcall(completion.apply, text, { start = 1, finish = 2 }, result.items[1]))
    t.eq(false, pcall(engine.complete, engine, { text = text, cursor = #text + 1 }))
  end)

  t.it("combines matching sources in order and gives the nearest, longest trigger priority", function()
    local function source(name, trigger, scope)
      return {
        name = name,
        trigger = trigger,
        scope = scope,
        complete = function(ctx)
          return { { label = name, insert = ctx.query } }
        end,
      }
    end
    local engine = completion.new {
      sources = {
        source("command", "/", "start"),
        source("short", "#"),
        source("first", "##"),
        source("second", "##"),
      },
    }
    local result = engine:complete { text = "/side read ##intro" }
    t.eq(2, #result.items)
    t.eq("first", result.items[1].source)
    t.eq("second", result.items[2].source)
    t.eq("intro", result.items[2].insert)
    t.eq({}, engine:complete({ text = "x##intro" }).items)
    t.eq({}, engine:complete({ text = "" }).items)
    t.eq("command", engine:complete({ text = "/side read" }).items[1].source)
  end)

  t.it("shares one GitHub lookup across consumers and ignores obsolete callbacks", function()
    local github = require("naive.sources.github")
    local a = completion.new { sources = { github } }
    local b = completion.new { sources = { github } }
    local start, finish, first, second
    naive.defer = function(ms, fn)
      if ms == 0 then
        assert(not start)
        start = fn
      end
    end
    os.getenv = function()
      return nil
    end
    naive.system = function(argv, opts, done)
      if argv[1] == "gh" then
        t.eq("auth", argv[2])
        return done { code = 0, stdout = "test-token" }
      end
      t.eq("git", argv[1])
      t.eq("/work", opts.cwd)
      done {
        code = 0,
        stdout = [[remote.origin.url git@github.com:A/B.git
remote.upstream.url https://github.com/other/b.git
remote.origin.gh-resolved base]],
      }
    end
    naive.net.request = function(url, opts, done)
      t.eq("https://api.github.com/graphql", url)
      local input = naive.json.decode(opts.body)
      t.eq({ owner = "a", name = "b" }, input.variables)
      assert(input.query:find("pullRequests") and input.query:find("states:OPEN"))
      finish = done
    end
    local loading = a:complete({ text = "#pr:1", cwd = "/work" }, function()
      error("obsolete")
    end)
    t.eq(true, loading.pending)
    start()
    a:complete({ text = "See #pr:2", cwd = "/work" }, function(r)
      first = r
    end)
    b:complete({ text = "#pr:1", cwd = "/work" }, function(r)
      second = r
    end)
    finish {
      status = 200,
      body = [[
      {"data":{"repository":{"items":{"nodes":
      [{"number":1,"title":"Docs","url":"https://github.com/a/b/pull/1"},
       {"number":2,"title":"Tests","url":"https://github.com/a/b/pull/2"}]
      }}}}
    ]],
    }
    t.eq(false, first.pending)
    t.eq(4, first.range.start)
    t.eq("#2", first.items[1].label)
    t.eq("#1", second.items[1].label)
    t.eq("github", second.items[1].source)
  end)

  t.it("looks up git remotes separately for identical paths on different hosts", function()
    local source = require("naive.sources.github").entries[1]
    local calls = {}
    naive.defer = function(ms, run)
      if ms == 0 then
        run()
      end
    end
    os.getenv = function()
      return nil
    end
    naive.host.system = function(argv, opts, done)
      t.eq("git", argv[1])
      t.eq("/work", opts.cwd)
      calls[#calls + 1] = opts.host or "local"
      done { code = 1 }
    end
    source.items { root = "/work" }
    source.items { root = "/work", host = "studio" }
    source.items { root = "/work", host = "studio" }
    t.eq({ "local", "studio" }, calls)
  end)

  t.it("uses GH_REPO for issues and rejects a host other than github.com", function()
    local source = require("naive.sources.github").entries[2]
    local override = "github.com/demo/app"
    os.getenv = function(key)
      if key == "GH_REPO" then
        return override
      end
    end
    naive.defer = function(ms, run)
      if ms == 0 then
        run()
      end
    end
    naive.system = function(argv, _, done)
      t.eq("gh", argv[1])
      t.eq("auth", argv[2])
      done { code = 0, stdout = "token" }
    end
    naive.net.request = function(_, opts, done)
      local input = naive.json.decode(opts.body)
      t.eq({ owner = "demo", name = "app" }, input.variables)
      assert(input.query:find("issues") and input.query:find("states:OPEN"))
      local nodes = { { number = 5, title = "Bug", url = "https://github.com/demo/app/issues/5" } }
      done { status = 200, body = naive.json.encode { data = { repository = { items = { nodes = nodes } } } } }
    end
    local items = source.items { root = "/pending" }
    t.eq("https://github.com/demo/app/issues/5", items[1].text)
    override = "other.example/demo/app"
    local _, hint = source.items { root = "/other" }
    t.eq("Expected a github.com repository", hint)
  end)

  t.it("adapts the same source for a draft without running a task", function()
    local engine = completion.new { sources = { (require("naive.sources.agents")) } }
    local result = engine:complete { text = "@co" }
    t.eq("@codex ", result.items[1].insert)
    local text = "@co review"
    local mid = engine:complete { text = text, cursor = 3 }
    t.eq("@codex review", (completion.apply(text, mid.range, mid.items[1])))
    local choices = engine:provider()("@co")
    t.eq("@codex ", choices[1].text)
    local inline = engine:complete { text = "Hello @co" }
    t.eq({ start = 6, finish = 9 }, inline.range)
    t.eq(nil, inline.items[1].detail)
  end)

  t.it("lets a plugin add a new trigger to the default composer", function(app)
    local engine = require("naive.defaults.completion")
    table.insert(engine.sources, {
      name = "ticket",
      trigger = "LIN-",
      complete = function(ctx)
        return { { label = ctx.query, insert = "ticket/" .. ctx.query } }
      end,
    })
    app:open("/work")
    app:draft("Fix LIN-12")
    app:insert()
    app:panes(100, 24)
    local floats = app:passive_floats(100, 24)
    assert(floats[1] and floats[1].rows[1]:find("12", 1, true))
    app:input_key("<Tab>")
    t.eq("Fix ticket/12", app:draft_text())
  end)
end)

t.describe("File mentions", function()
  t.it("shares searches, preserves FFF order and inserts only the relative path", function()
    local engine = completion.new { sources = { (require("naive.sources.files")) } }
    local start, expire, result
    local opened = 0
    naive.defer = function(ms, fn)
      if ms == 0 then
        assert(not start)
        start = fn
      elseif ms == 60000 then
        expire = fn
      end
    end
    naive.fs.index = function(cwd)
      t.eq("/checkout", cwd)
      opened = opened + 1
      return function(query, limit)
        t.eq(50, limit)
        if query == "codex" then
          return { "@codex" }
        end
        t.eq("mf", query)
        return { "src/Main file.rs", "docs/MF.md", "bad\nfile" }
      end
    end
    local suggest = engine:provider { cwd = "/checkout" }
    t.eq({}, suggest("a@b"))
    assert(not start)
    local text = "Read @mf later"
    local ctx = { text = text, cursor = #"Read @mf", cwd = "/checkout" }
    t.eq(
      true,
      engine:complete(ctx, function(r)
        result = r
      end).pending
    )
    t.eq({}, suggest("Read @./mf"))
    engine:complete(ctx, function(r)
      result = r
    end)
    start()
    t.eq(false, result.pending)
    t.eq(2, #result.items)
    t.eq("Main file.rs", result.items[1].label)
    t.eq("src/", result.items[1].detail)
    t.eq("Read src/Main file.rs later", (completion.apply(text, result.range, result.items[1])))
    t.eq("Read src/Main file.rs ", suggest("Read @./mf")[1].text)
    start = nil
    t.eq({}, suggest("@codex"))
    start()
    t.eq("./@codex ", suggest("@codex")[1].text)
    t.eq(1, opened)
    expire()
    start = nil
    t.eq({}, suggest("@mf"))
    start()
    t.eq(2, opened)
  end)

  t.it("reports an indexing failure without hiding agent suggestions", function()
    local engine = require("naive.defaults.completion")
    local start
    naive.defer = function(ms, fn)
      if ms == 0 then
        start = fn
      end
    end
    naive.fs.index = function()
      error("missing checkout")
    end
    local ctx = { text = "@co", session = { root = "/missing" } }
    t.eq(true, engine:complete(ctx).pending)
    start()
    local result = engine:complete(ctx)
    t.eq(false, result.pending)
    t.eq("@codex ", result.items[1].insert)
    assert(result.hint:find("missing checkout"))
  end)
end)

t.describe("Mention text", function()
  t.it("keeps model labels in previews and leaves unrelated links visible", function()
    local conversation = require("naive.conversation")
    local preview = "Ask @[Opus](model:opencode:vendor/opus:latest) about @[docs](https://example.com)"
    t.eq("Ask @Opus about @[docs](https://example.com)", conversation.title { preview = preview })
  end)

  t.it("maps UTF-8 labels to the chosen UUID even for duplicate titles", function()
    local source = require("naive.mentions")
    local first = "@[Diseño del menú](session:019a-abcd)"
    local second = "@[Diseño del menú](session:019b-ef01)"
    local before = "Compará 🍊 "
    local middle = before .. first .. " con "
    local draft = middle .. second
    t.eq({
      { start = #before, finish = #before + #first, text = "@Diseño del menú" },
      { start = #middle, finish = #draft, text = "@Diseño del menú" },
    }, source.conceal(draft))
    t.eq({}, source.conceal(first:sub(1, -2)))
  end)
end)

t.describe("Lua completion popup", function()
  t.it(
    "renders above the composer, navigates by keys and wheel, accepts by click/Tab/Enter, and dismisses",
    function(app)
      local remove <close> = setmetatable({}, {
        __close = naive.slash.add("status", function() end, "Show status"),
      })
      app:open("/work")
      app:draft("/")
      app:insert()
      local panes = app:panes(100, 24)
      local prompt
      for _, pane in ipairs(panes) do
        if pane.prompt then
          prompt = pane
          break
        end
      end
      assert(prompt)
      local floats = app:passive_floats(100, 24)
      t.eq(1, #floats)
      local menu = floats[1]
      t.eq(prompt.bounds.x, menu.x)
      t.eq(prompt.bounds.width, menu.width)
      assert(menu.y + menu.height - 1 == prompt.bounds.y)
      assert(not table.concat(menu.rows, "\n"):find("▌", 1, true))
      assert(menu.rows[#menu.rows]:find("1/", 1, true))
      assert(menu.rows[#menu.rows]:find("Tab complete", 1, true))

      app:input_key("<Down>")
      app:panes(100, 24)
      local down = app:passive_floats(100, 24)[1]
      assert(down.rows[#down.rows]:find("2/", 1, true))

      app:input_key("<C-n>")
      app:panes(100, 24)
      local ctrl_n = app:passive_floats(100, 24)[1]
      assert(ctrl_n.rows[#ctrl_n.rows]:find("3/", 1, true))

      app:input_key("<C-p>")
      app:panes(100, 24)
      local ctrl_p = app:passive_floats(100, 24)[1]
      assert(ctrl_p.rows[#ctrl_p.rows]:find("2/", 1, true))

      app:scroll_passive(1, 1, -1)
      app:panes(100, 24)
      local scrolled = app:passive_floats(100, 24)[1]
      assert(scrolled.rows[#scrolled.rows]:find("1/", 1, true))

      app:click_passive(1, 1, 1)
      t.eq("/side ", app:draft_text())
      app:panes(100, 24)
      t.eq(0, #app:passive_floats(100, 24))

      app:draft("/s")
      app:panes(100, 24)
      app:passive_floats(100, 24)
      app:input_key("<Down>")
      app:panes(100, 24)
      app:passive_floats(100, 24)
      app:input_key("<Up>")
      app:panes(100, 24)
      app:passive_floats(100, 24)
      app:input_key("<CR>")
      t.eq("/side ", app:draft_text())

      app:draft("/si")
      app:panes(100, 24)
      t.eq(1, #app:passive_floats(100, 24))
      app:normal()
      t.eq(0, #app:passive_floats(100, 24))
    end
  )

  t.it("shows an empty-result hint in the margin and adapts hints to narrow widths", function(app)
    table.insert(require("naive.defaults.completion").sources, {
      name = "empty-hint",
      trigger = "!",
      complete = function()
        return {}, "Searching…"
      end,
    })
    app:open("/work")
    app:draft("Find !")
    app:insert()
    app:panes(90, 24)
    local floats = app:passive_floats(90, 24)
    t.eq(1, #floats)
    t.eq(0, #floats[1].clickable)
    t.eq({ "Searching…" }, floats[1].rows)
    app:normal()
    t.eq(0, #app:passive_floats(90, 24))

    app:draft("/")
    app:insert()
    app:panes(40, 14)
    local narrow = app:passive_floats(40, 14)[1]
    assert(narrow and narrow.width <= 40)
    assert(narrow.rows[#narrow.rows]:find("1/", 1, true))
  end)

  t.it("lets a custom input attach and close an independent completion menu", function(app)
    local ui = require("naive.ui")
    local menu = ui.completion.new { max_rows = 3 }
    local submitted
    ui.root(function(ctx)
      local key = "custom-input"
      local attached = menu:attach {
        key = key,
        text = ctx.draft_text,
        active = ctx.active ~= nil,
        complete = function(text)
          if text:sub(1, 1) == ":" and not text:find(" ", 1, true) then
            return {
              { text = ":alpha ", label = ":alpha", detail = "First" },
              { text = ":beta ", label = ":beta", detail = "Second" },
            }
          end
          return {}
        end,
        on_accept = function(text)
          naive.sessions.set_draft(ctx.active, text, { undo = true })
        end,
        on_submit = function(text)
          submitted = text
        end,
      }
      return ui.column {
        ui.text("Body"),
        ui.input {
          key = key,
          buffer = ctx.draft,
          vim = true,
          height = 4,
          margin_top = 1,
          insert_keys = attached.insert_keys,
          on_submit = attached.on_submit,
        },
      }
    end)
    app:open("/work")
    app:draft(":")
    app:insert()
    app:panes(60, 16)
    local floats = app:passive_floats(60, 16)
    t.eq(1, #floats)
    assert(floats[1].rows[1]:find(":alpha", 1, true))
    assert(floats[1].rows[2]:find(":beta", 1, true))
    app:input_key("<Down>")
    app:input_key("<Tab>")
    t.eq(":beta ", app:draft_text())
    app:panes(60, 16)
    app:input_key("<CR>")
    t.eq(":beta ", submitted)
    menu:close()
    app:draft(":")
    app:panes(60, 16)
    t.eq(0, #app:passive_floats(60, 16))
    app:input_key("<Tab>")
    t.eq(":", app:draft_text())
    submitted = nil
    app:input_key("<CR>")
    t.eq(":", submitted)
  end)

  t.it("does not swallow submit or tab when an input starts at y == 0", function(app)
    local ui = require("naive.ui")
    local menu = ui.completion.new()
    local submitted
    ui.root(function(ctx)
      local key = "top-input"
      local attached = menu:attach {
        key = key,
        text = ctx.draft_text,
        active = ctx.active ~= nil,
        complete = function(text)
          if text == ":" then
            return { { text = ":alpha ", label = ":alpha", detail = "First" } }
          end
          return {}
        end,
        on_accept = function(text)
          naive.sessions.set_draft(ctx.active, text, { undo = true })
        end,
        on_submit = function(text)
          submitted = text
        end,
      }
      return ui.column {
        ui.input {
          key = key,
          buffer = ctx.draft,
          vim = true,
          height = 3,
          insert_keys = attached.insert_keys,
          on_submit = attached.on_submit,
        },
        ui.text("Below"),
      }
    end)
    app:open("/work")
    app:draft(":")
    app:insert()
    app:panes(60, 16)
    t.eq(0, #app:passive_floats(60, 16))
    app:input_key("<Tab>")
    t.eq(":", app:draft_text())
    app:input_key("<CR>")
    t.eq(":", submitted)
    menu:close()
  end)
end)
