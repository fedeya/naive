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
