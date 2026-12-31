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
end)
