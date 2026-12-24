local t = require("test")
local tools = naive.tools
require("naive.dev").setup("/work/naive")

t.it("only offers development controls inside the trusted checkout", function(app)
  app:open("/work/other")
  local other = app:current()
  local _, notes = tools.describe(other)
  assert(not notes:find("dev_start"))
  assert(not pcall(tools.call, other, nil, "dev_screen", {}))
  app:open("/work/naive")
  local session = app:current()
  local _, instructions = tools.describe(session)
  assert(instructions:find("dev_start"))
  t.eq("/work/naive/scripts/preview", tools.program("dev_screen"))
  t.eq({ "click", "--", "4", "8" }, tools.call(session, nil, "dev_click", { x = 4, y = 8 }))
  t.eq({ "type", "--", "--config=bad" }, tools.call(session, nil, "dev_type", { text = "--config=bad" }))
  assert(not pcall(tools.call, session, nil, "dev_click", { x = -1, y = 8 }))
  assert(not pcall(tools.call, session, nil, "dev_screen", { cwd = "/work/other" }))
  assert(not pcall(tools.call, session, nil, "dev_keys", {}))
end)

t.it("opens the preview in a new split", function(app)
  app:open("/work/naive")
  app:panes(140, 30)
  app:feed(":")
  app:filter("dev")
  app:feed("<CR>")
  local panes = app:panes(140, 30)
  for _, pane in ipairs(panes) do
    if pane.focused and not pane.transcript and not pane.prompt then return end
  end
  error("expected the preview split to take focus")
end)
