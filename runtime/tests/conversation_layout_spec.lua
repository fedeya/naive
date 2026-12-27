local t = require("test")
local ui = naive.ui

t.it("places named parts around hidden anchors and replaces them on reload", function()
  local parts = ui.parts {
    { "one", function(ctx) return ctx end },
    { "hidden", function() end },
    { "two", function() return 2 end },
  }
  parts:after("hidden", "badge", function() return "old" end)
  parts:after("hidden", "badge", function() return "new" end)
  t.eq({ 1, "new", 2 }, parts:render(1))
  parts:before("one", "two")
  t.eq({ 2, 1, "new" }, parts:render(1))
  parts:after("badge", "two")
  parts:remove("badge")
  t.eq({ 2, 1 }, parts:render(1, "two", "hidden", "one"))
  assert(not pcall(parts.before, parts, "typo", "one"))
  t.eq({ 1, 2 }, parts:render(1))
end)

t.it("lets a window choose a different layout while keeping the configured components", function(app)
  require("naive.defaults").setup {
    sidebar = false,
    requests = function() return ui.text("Review", { height = 1 }) end,
    conversation = function(ctx, parts)
      return ui.column(parts:render(ctx, "composer", "queued", "transcript", "requests"))
    end,
  }
  app:open("/work")
  local panes = app:panes(80, 18)
  assert(panes[1].prompt and panes[2].transcript)
  t.eq({ "Review" }, panes[3].lines)
end)

t.it("composes a window from scratch even when optional rows are absent", function(app)
  require("naive.defaults").setup {
    sidebar = false,
    conversation = function(ctx)
      return ui.column {
        ctx.queued(),
        ui.text("Header", { height = 1 }),
        ctx.activity(),
        ctx.history(),
        ctx.requests(),
        ctx.composer(),
      }
    end,
  }
  app:open("/work")
  local panes = app:panes(80, 18)
  t.eq({ "Header" }, panes[1].lines)
  assert(panes[2].transcript and panes[3].prompt)
  t.eq(1, panes[2].bounds.y)
end)

t.it("keeps the order and size of a row with optional children", function()
  local row = ui.row { nil, ui.text("first"), nil, nil, ui.text("last"), height = 1 }
  t.eq({ "first", "last", 1, 2 }, { row[1].text, row[2].text, row.height, #row })
end)

t.it("publishes conversation state only after composing the document", function(app)
  local seen, previous
  require("naive.defaults").setup {
    sidebar = false,
    conversation = function(ctx)
      local state = ctx.window.state
      previous = state.reading
      local node = ctx.history()
      assert(state.reading == previous, "history mutated the window during layout")
      seen = state
      return node
    end,
  }
  app:open("/work")
  app:turn("Question", "Answer")
  app:panes(80, 22)
  assert(seen and type(seen.reading) == "function" and seen.reading ~= previous)
end)
