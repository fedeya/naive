-- Run through the CLI so these checks exercise the real TUI and backend bridge.
local a = naive.headless.new()
local b = naive.headless.new({ width = 64, height = 16 })
for _, app in ipairs({ a, b }) do
  app:open("/work/project")
  app:submit("hello")
end
a:notify("reply", { session = 1, text = "only A" })
b:notify("reply", { session = 1, text = "only B" })
assert(a:screen():find("only A") and not a:screen():find("only B"))
assert(b:screen():find("only B") and not b:screen():find("only A"))

local cells = b:cells()
b:resize(48, 12)
assert(b:inspect().size[1] == 48)
local count, styled = 0, false
for x, y, symbol, fg, bg in cells do
  assert(x == count % 64 and y == count // 64)
  assert(type(symbol) == "string")
  if fg or bg then styled = true end
  count = count + 1
end
assert(count == 64 * 16 and styled)
