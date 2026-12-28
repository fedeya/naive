local app = naive.headless.new { width = 110, height = 28, backend = "history" }
app:open("/work/alpha")
app:submit("Alpha task")
app:notify("append", { text = "alpha output" })
app:notify("finish", {})

app:open("/work/beta")
app:submit("Beta task")
app:notify("append", { text = "beta output" })
app:notify("finish", {})

app:open("/work/gamma")
app:submit("Gamma task")
app:notify("append", { text = "gamma output" })
app:notify("finish", {})

assert(app:inspect().session == 3)
app:feed("<Esc><leader><leader>")
app:wait(40)
local picker = app:screen()
assert(picker:find("quickfix", 1, true), picker)
app:feed("<C-q>")
local drawer = app:screen()
assert(drawer:find("Quickfix", 1, true), drawer)
assert(drawer:find("Gamma task", 1, true), drawer)
assert(drawer:find("Beta task", 1, true), drawer)
assert(drawer:find("Alpha task", 1, true), drawer)

app:feed("<Down><CR>")
app:wait(40)
local landed = app:inspect().session
assert(landed ~= 3, "expected selecting second quickfix item to switch session")

app:feed("<C-o>")
app:wait(40)
assert(app:inspect().session == 3, "expected Ctrl-o to return to gamma before quickfix jump")

app:feed("]q")
app:wait(40)
local next_session = app:inspect().session
assert(next_session ~= landed, "expected ]q to advance to the next quickfix item")

app:feed("[q")
app:wait(40)
assert(app:inspect().session == landed, "expected [q to return to the previous quickfix item")

app:feed(":copen<CR>")
local reopened = app:screen()
assert(reopened:find("●", 1, true), reopened)
app:feed("<C-x>")
local dropped = app:screen()
assert(dropped:find("2/2", 1, true), dropped)
app:feed("<Esc>q")
assert(app:inspect().dialog == naive.json.null, "expected quickfix drawer to close")
