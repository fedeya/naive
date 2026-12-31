local t = require("test")

t.describe("naive.fuzzy", function()
  t.it("matches a single candidate with smart case, Unicode folding and 1-based positions", function()
    local score, pos = naive.fuzzy.match("Übersicht", "uber", { positions = true })
    assert(score and score > 0)
    t.eq({ 1, 2, 3, 4 }, pos)

    local upper = naive.fuzzy.match("Übersicht", "UBER")
    t.eq(nil, upper)

    local ignored = naive.fuzzy.match("Übersicht", "UBER", { case = "ignore" })
    assert(ignored and ignored > 0)

    local strict = naive.fuzzy.match("Übersicht", "uber", { normalize = false })
    t.eq(nil, strict)

    local empty_score, empty_pos = naive.fuzzy.match("anything", "", { positions = true })
    t.eq(0, empty_score)
    t.eq({}, empty_pos)
  end)

  t.it("filters and ranks a list with top-k limit and reusable corpus", function()
    local items = {
      "src/composer/helpers/other.lua",
      "docs/ui.md",
      "src/composer.lua",
      "runtime/tests/picker_spec.lua",
    }
    local corpus = naive.fuzzy.new(items, { paths = true })
    t.eq(4, corpus:len())
    t.eq(4, #corpus)

    local hits = corpus:search("cmpsr", { limit = 2, positions = true })
    t.eq(2, #hits)
    t.eq(3, hits[1].index)
    t.eq(1, hits[2].index)
    assert(hits[1].score >= hits[2].score)
    t.eq({ 5, 7, 8, 10, 12 }, hits[1].positions)

    local one_shot = naive.fuzzy.filter(items, "lua picker", { limit = 1 })
    t.eq(1, #one_shot)
    t.eq(4, one_shot[1].index)
    t.eq(nil, one_shot[1].positions)

    local all = corpus:search("", { limit = 2 })
    t.eq({ { index = 1, score = 0 }, { index = 2, score = 0 } }, all)
  end)

  t.it("rejects invalid options and non-string items", function()
    assert(not pcall(naive.fuzzy.filter, { "a" }, "a", { limit = 0 }))
    assert(not pcall(naive.fuzzy.filter, { "a" }, "a", { case = "weird" }))
    assert(not pcall(naive.fuzzy.filter, { "a" }, "a", { unknown = true }))
    assert(not pcall(naive.fuzzy.new, { 123 }))
  end)

  t.it("returns 1-based Unicode codepoint positions across multi-codepoint graphemes", function()
    local label = "👩‍💻 task"
    local score, pos = naive.fuzzy.match(label, "task", { positions = true })
    assert(score and score > 0)
    t.eq({ 5, 6, 7, 8 }, pos)

    local hits = naive.fuzzy.new({ label }):search("task", { positions = true })
    t.eq(1, #hits)
    t.eq({ 5, 6, 7, 8 }, hits[1].positions)

    local _, combined = naive.fuzzy.match("e\u{0301}x", "e", { positions = true })
    t.eq({ 1, 2 }, combined)
  end)

  t.it("fuzzy matches command names, :set options, and :set values with exact match first", function()
    local options = {
      {
        id = "model",
        label = "Model",
        value = "claude-sonnet-4-6",
        choices = {
          { id = "claude-sonnet-4-6", label = "Sonnet 4.6" },
          { id = "claude-opus-4-6", label = "Opus 4.6" },
        },
      },
      {
        id = "reasoning",
        label = "Reasoning",
        value = "medium",
        choices = {
          { id = "low", label = "Low" },
          { id = "medium", label = "Medium" },
          { id = "high", label = "High" },
        },
      },
    }

    local cmds = naive.commands.complete("stloc", options)
    t.eq("setlocal", cmds[1].label)
    assert(cmds[1].positions and #cmds[1].positions == 5)

    local exact = naive.commands.complete("set", options)
    t.eq("set", exact[1].label)

    local keys = naive.commands.complete("set rsn", options)
    t.eq("reasoning", keys[1].label)

    local values = naive.commands.complete("set model=opus", options)
    t.eq("claude-opus-4-6", values[1].label)
    t.eq({ 8, 9, 10, 11 }, values[1].positions)

    local verb = naive.commands.complete("set verbosity=cmp", options)
    t.eq("compact", verb[1].label)

    local prompt_values = naive.commands.complete("set model=opus", options, true)
    t.eq("claude-opus-4-6", prompt_values[1].label)

    local static =
      { { label = "alpha", text = "x alpha", detail = "" }, { label = "beta", text = "x beta", detail = "" } }
    local filtered = naive.commands.filter(static, "bt")
    t.eq("beta", filtered[1].label)
    t.eq({ 1, 3 }, filtered[1].positions)
    t.eq(nil, static[2].positions)
  end)
end)
