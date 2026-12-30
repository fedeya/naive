local app = naive.headless.new { width = 120, height = 28, backend = "history" }
app:open("/work/alpha")
app:lua([[
function read()
  return naive.ui.document_state()
end
]])
app:submit("First prompt")
app:notify("append", { text = ("alpha intro\n"):rep(20) .. "alpha_top" })
app:notify("finish", {})
app:submit("Second prompt")
app:notify("append", { text = ("middle filler\n"):rep(25) .. "needle_target" })
app:notify("finish", {})
app:submit("Third prompt")
app:notify("append", { text = ("bottom lines\n"):rep(25) .. "alpha_bottom" })
app:notify("finish", {})

app:open("/work/beta")
app:submit("Beta task")
app:notify("append", { text = "beta response" })
app:notify("finish", {})

app:open("/work/gamma")
app:submit("Gamma task")
app:notify("append", { text = "gamma response" })
app:notify("finish", {})

app:feed("<Esc><leader><leader>")
app:type("alpha")
app:feed("<CR>")
app:wait(40)
assert(app:inspect().session == 1, "expected smart picker to open alpha")
app:feed(":clearjumps<CR>")

app:feed("<C-k>G")
app:lua([[
local state = read()
assert(state and state.key and state.window, "expected focused document key and window")
assert(state.follow, "expected live follow at bottom")
local by_win = naive.ui.document_state(state.window)
assert(by_win and by_win.key == state.key, "expected lookup by window id")
]])

app:feed("gg")
app:lua([[
local state = read()
assert(state and not state.follow and state.cursor.item == "1/item/0:", "expected jump to first turn")
]])

app:feed("/needle_target<CR>")
app:lua([[
local state = read()
assert(state and state.cursor and state.cursor.item:match("^2/"),
  "expected cursor in turn 2: " .. tostring(state and state.cursor and state.cursor.item))
needle_item = state.cursor.item
needle_line = state.cursor.line
]])

app:feed("<C-o>")
app:lua([[
local state = read()
assert(state and state.cursor and state.cursor.item == "1/item/0:", "expected Ctrl-o to return to turn 1")
]])

app:feed("<C-o>")
app:lua([[
local state = read()
assert(state and state.follow, "expected second Ctrl-o to restore live follow at bottom")
]])

app:feed("<C-i>")
app:lua([[
local state = read()
assert(state and state.cursor and state.cursor.item == "1/item/0:", "expected Ctrl-i to return to turn 1")
]])

app:feed("<Tab>")
app:lua([[
local state = read()
assert(state and state.cursor and state.cursor.item == needle_item and state.cursor.line == needle_line,
  "expected unclaimed Tab to act as Ctrl-i and return to needle_target")
]])

app:feed("<leader><leader>")
app:type("beta")
app:feed("<CR>")
app:wait(40)
assert(app:inspect().session == 2, "expected smart picker to open beta")

app:feed("<leader><leader>")
app:type("gamma")
app:feed("<CR>")
app:wait(40)
assert(app:inspect().session == 3, "expected smart picker to open gamma")

app:feed("<C-o>")
app:wait(40)
assert(app:inspect().session == 2, "expected Ctrl-o to return to beta")

app:feed("<C-o>")
app:wait(80)
assert(app:inspect().session == 1, "expected second Ctrl-o to return to alpha")
app:lua([[
local state = read()
assert(state and not state.follow and state.cursor.item == needle_item and state.cursor.line == needle_line,
  "expected exact cursor restored in alpha: " .. tostring(state and state.cursor and state.cursor.item))
]])

app:feed("<C-i>")
app:wait(40)
assert(app:inspect().session == 2, "expected Ctrl-i to advance to beta")

app:feed(":jumps<CR>")
local screen = app:screen()
assert(screen:find("Jumps", 1, true), screen)
assert(screen:find("current", 1, true), screen)
app:feed("<Up><CR>")
app:wait(40)
assert(app:inspect().session == 3, "expected selecting newer jump in :jumps to focus gamma")
