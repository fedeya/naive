local t = require("test")
local completion = require("naive.completion")

t.describe("Completion without an input", function()
  t.it("applies a literal trigger at a UTF-8 cursor without consuming the suffix", function()
    local prefix = "🍊\nLeé "
    local text = prefix .. "[[gu después"
    local engine = completion.new({ sources = {
      {
        name = "wiki", trigger = "[[",
        complete = function(ctx)
          t.eq("gu", ctx.query)
          t.eq("/repo", ctx.cwd)
          return { { label = "Guía", insert = "[[Guía]]" } }
        end,
      },
    } })
    local result = engine:complete({ text = text, cursor = #prefix + 4, cwd = "/repo" })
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
        name = name, trigger = trigger, scope = scope,
        complete = function(ctx)
          return { { label = name, insert = ctx.query } }
        end,
      }
    end
    local engine = completion.new({ sources = {
      source("command", "/", "start"), source("short", "#"),
      source("first", "##"), source("second", "##"),
    } })
    local result = engine:complete({ text = "/side read ##intro" })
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
    local a = completion.new({ sources = { github } })
    local b = completion.new({ sources = { github } })
    local start, finish, first, second
    naive.defer = function(ms, fn)
      if ms == 0 then assert(not start) start = fn end
    end
    naive.system = function(argv, opts, done)
      t.eq("pr", argv[2])
      t.eq("/work", opts.cwd)
      finish = done
    end
    local loading = a:complete({ text = "#pr:1", cwd = "/work" }, function() error("obsolete") end)
    t.eq(true, loading.pending)
    start()
    a:complete({ text = "See #pr:2", cwd = "/work" }, function(r) first = r end)
    b:complete({ text = "#pr:1", cwd = "/work" }, function(r) second = r end)
    finish({ code = 0, stdout = [[
      [{"number":1,"title":"Docs","url":"https://github.com/a/b/pull/1"},
       {"number":2,"title":"Tests","url":"https://github.com/a/b/pull/2"}]
    ]] })
    t.eq(false, first.pending)
    t.eq(4, first.range.start)
    t.eq("#2", first.items[1].label)
    t.eq("#1", second.items[1].label)
    t.eq("github", second.items[1].source)
  end)

  t.it("adapts the same source for a draft without running a task", function()
    local engine = completion.new({ sources = { (require("naive.sources.agents")) } })
    local result = engine:complete({ text = "@co" })
    t.eq("@codex ", result.items[1].insert)
    local text = "@co review"
    local mid = engine:complete({ text = text, cursor = 3 })
    t.eq("@codex review", (completion.apply(text, mid.range, mid.items[1])))
    local choices = engine:provider()("@co")
    t.eq("@codex ", choices[1].text)
    local inline = engine:complete({ text = "Hello @co" })
    t.eq({ start = 6, finish = 9 }, inline.range)
    t.eq(nil, inline.items[1].detail)
  end)

  t.it("lets a plugin add a new trigger to the default composer", function(app)
    local engine = require("naive.defaults.completion")
    table.insert(engine.sources, {
      name = "ticket", trigger = "LIN-",
      complete = function(ctx)
        return { { label = ctx.query, insert = "ticket/" .. ctx.query } }
      end,
    })
    app:open("/work")
    app:draft("Fix LIN-12")
    for _, pane in ipairs(app:panes(100, 24)) do
      if pane.prompt then return t.eq({ "Fix ticket/12" }, pane.completions) end
    end
    error("missing composer")
  end)
end)
