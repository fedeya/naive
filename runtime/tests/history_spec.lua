local t = require("test")
local ui = naive.ui
require("naive.defaults").setup { sidebar = false }
local function setup(app)
  app:open("/demo")
  app:turn("First question", "First **answer**")
  app:turn("Second question", "Second answer")
  local function key(keys)
    app:feed(keys)
    app:panes(80, 22)
  end
  app:panes(80, 22)
  return key
end
t.it("navigates native history with motions, visual selections and turn exports", function(app)
  local key = setup(app)
  key("gg")
  key("yit")
  t.eq("User: First question\n\nAssistant: First **answer**", naive.registers.get().text)
  key("}")
  key("V")
  key("y")
  t.eq("First answer", naive.registers.get().text)
  key("{")
  key("v")
  key("it")
  key("j")
  key("y")
  assert(naive.registers.get().text:find("Second question", 1, true))
  key("G")
  key("v")
  key("at")
  key("y")
  t.eq("User: Second question\n\nAssistant: Second answer", naive.registers.get().text)
end)
t.it("remembers independent readers for the four built-in projections", function(app)
  local key = setup(app)
  local buffers = {}
  for _, name in ipairs { "full", "compact", "summary", "minimal" } do
    naive.transcript.render = naive.transcript.views[name]
    app:panes(79, 22)
    key("gg")
    key("yit")
    local buffer = naive.buffers.get_or_create(app:current().conversation, "history/" .. name)
    assert(buffer.revision > 0 and not buffers[buffer])
    buffers[buffer] = true
  end
end)
