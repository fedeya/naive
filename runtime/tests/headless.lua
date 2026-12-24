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

-- Actions run inside the chosen UI state and go through normal dispatch.
assert(a:lua("probe = 12; print('hi'); return naive.projects.current()") == 'hi\n"/work/project"')
assert(a:lua("=probe") == "12" and b:lua("=probe") == "nil")
local before = #a:inspect().windows
a:lua("naive.windows.split('right')")
assert(#a:inspect().windows == before + 1)
a:lua("naive.projects.open('/work/other')")
assert(a:lua("=naive.projects.current()") == '"/work/other"')

local ui = naive.headless.new()
ui:open("/work/example")
assert(ui:screen():find("Sessions"))
ui:feed("<Esc>:lua naive.g.hide_sidebar = true<CR>")
assert(not ui:screen():find("Sessions"))
ui:feed(":lua print('split'); naive.windows.split('right')<CR>")
ui:wait(10)
assert(ui:inspect().notice == "split")
assert(select(2, ui:screen():gsub("Transcript · live", "")) == 2)

-- Wait for a synthetic checkout with a submitted prompt and a separate draft.
local pending = naive.headless.new({ width = 60, height = 14 })
pending:lua([[
  require("naive.checkouts").create = function(_, done, report)
    finish_checkout = done
    report("Creating worktree naive/test")
  end
  naive.sessions.create({ cwd = "/work/project", prepare = true })
]])
pending:type("First prompt")
pending:feed("<CR>")
local screen = pending:screen()
assert(screen:find("› First prompt") and screen:find("Write a message…"), screen)
assert(screen:find("Creating worktree naive/test · %ds") and not screen:find("interrupt"), screen)
pending:type("Next draft")
pending:feed("<CR>")
pending:lua([[
  local turns = naive.sessions.turns(1)
  assert(#turns == 1 and turns[1].status == "queued" and turns[1].prompt == "First prompt")
  finish_checkout({ cwd = "/work/tree" })
]])
screen = pending:screen()
assert(screen:find("Next draft") and not screen:find("Creating worktree"), screen)
pending:lua([[
  local turns = naive.sessions.turns(1)
  assert(#turns == 1 and turns[1].status == "working" and turns[1].prompt == "First prompt")
]])
