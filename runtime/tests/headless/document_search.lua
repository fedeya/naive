local app = naive.headless.new { width = 90, height = 24 }
app:open("/work/search")
app:feed("<Esc>")
app:lua([[
  ui = naive.ui
  local res = naive.resources.create {
    render = function(win) return ui.document { key = "body", buffer = win.primary } end,
  }
  doc = naive.buffers.get_or_create(res, "report")
  table_source = "| Name | Link |\n|---|---|\n| first | [Zebra](https://example.test/zebra) |"
  local lines = {}
  for i = 1, 60 do lines[i] = { id = tostring(i), text = "row " .. i } end
  lines[3].text = "needle one and needle two"
  lines[40].text = ("long "):rep(30) .. "Needle wrapped"
  items = {
    { id = "text", lines = lines },
    { id = "photo", lines = { { id = "p", media = { width_px = 40, height_px = 40, max_rows = 4, alt = "Sunset over Café 界" } } } },
    { id = "grid", markdown_table = table_source },
    { id = "end", lines = { { id = "e", text = "the end" } } },
  }
  doc:replace(items)
  naive.keymap.set("n", "X", function(ctx) at = ctx end, { buffer = doc })
  naive.keymap.set("x", "X", function(ctx) at = ctx end, { buffer = doc })
  notices = {}
  local notify = naive.notify
  naive.notify = function(text, ...) notices[#notices + 1] = text; return notify(text, ...) end
  ui.root(function() return ui.document { key = "root", buffer = doc } end)
]])

local function press(keys, client)
  client = client or app
  client:feed(keys)
  client:wait(20)
end
local function at(item, line, byte, client)
  client = client or app
  press("X", client)
  client:lua(([[
    local c = at.cursor
    assert(c.item == %q and c.line == %q and c.byte == %d, c.item .. "/" .. c.line .. "/" .. c.byte)
  ]]):format(item, line, byte))
end
local function top(client)
  return (client or app):lua([[=at.top.line .. ":" .. at.top.byte]])
end
local function row_of(text, client)
  client = client or app
  local y = 0
  for line in (client:screen() .. "\n"):gmatch("(.-)\n") do
    local x = line:find(text, 1, true)
    if x then
      return utf8.len(line:sub(1, x - 1)), y
    end
    y = y + 1
  end
  error(text .. " is not on screen\n" .. client:screen())
end
local function background(x, y)
  for col, row, _, _, bg in app:cells() do
    if col == x and row == y then
      return bg
    end
  end
end
local function color(name)
  return (app:lua(("=naive.ui.highlight.get(%q).bg"):format(name)):match("#%x+"))
end
local function searching()
  local bar = color("search.bar")
  for _, _, _, _, bg in app:cells() do
    if bg == bar then
      return true
    end
  end
  return false
end
local function last_notice(text)
  app:lua(([[local n = notices[#notices]; assert(n and n:find(%q, 1, true), tostring(n))]]):format(text))
end

press("gg")
at("text", "1", 0)
local start = top()

press("/needle")
assert(searching() and app:screen():find(" / needle", 1, true), app:screen())
do
  local x, y = row_of("needle one")
  local u, v = row_of("needle two")
  local current, other, plain = background(x + 1, y), background(u, v), background(u + 7, v)
  assert(current ~= other and other ~= plain and current ~= plain, current .. other .. plain)
end
press("<CR>")
assert(not searching(), app:screen())
do
  local x, y = row_of("needle one")
  local u, v = row_of("needle two")
  assert(background(x + 1, y) == color("search.current"), background(x + 1, y))
  assert(background(u, v) == color("search"), background(u, v))
end
at("text", "3", 0)
press("n")
at("text", "3", 15)

assert(not app:screen():find("wrapped", 1, true))
press("n")
assert(app:screen():find("Needle wrapped", 1, true), app:screen())
at("text", "40", 150)
do
  local x, y = row_of("Needle wrapped")
  assert(y > 2 and y < 21, y)
  assert(background(x + 1, y) == color("search.current"))
end
press("n")
at("text", "3", 0)
last_notice("continued from the start")
press("N")
at("text", "40", 150)
last_notice("continued from the end")
press("N")
at("text", "3", 15)
press("2n")
at("text", "3", 0)

press("j")
do
  local x, y = row_of("needle one")
  assert(background(x, y) ~= color("search"), "a motion clears the matches")
end

press("gg?NEEDLE<CR>")
last_notice("No matches for NEEDLE")
at("text", "1", 0)
press("?needle<CR>")
at("text", "40", 150)
press("n")
at("text", "3", 15)
press("N")
at("text", "40", 150)
press("gg/Needle<CR>")
at("text", "40", 150)
press("n")
at("text", "40", 150)

press("gg/zebra<CR>")
at("grid", "2", 6)
app:lua([[
  local first = table_source:find("Zebra", 1, true) - 1
  assert(at.cursor.source_byte == first, tostring(at.cursor.source_byte))
]])
press("n")
at("grid", "2", 6)
press("gg/example<CR>")
at("text", "1", 0)
last_notice("No matches for example")
press("/│<CR>")
at("text", "1", 0)

press("/café<CR>")
at("photo", "p", 0)
press("yy")
assert(app:inspect().clipboard:find("Sunset over Café 界", 1, true), app:inspect().clipboard)

press("gg20jl")
at("text", "21", 1)
local before = top()
press("/zebra")
assert(app:screen():find("Zebra", 1, true), app:screen())
press("<Esc>")
at("text", "21", 1)
assert(top() == before, top() .. " instead of " .. before)
assert(not app:screen():find("Zebra", 1, true))
press("n")
at("photo", "p", 0)

app:scroll(5, 5, "down")
app:wait(20)
press("X")
local scrolled = top()
press("/row 2")
press("<BS>9")
press("<C-c>")
press("X")
assert(top() == scrolled, top())

press("gg/row 7")
press("<Esc>")
at("text", "1", 0)
assert(top() == start)

press("ggv/one<CR>")
app:lua("at = nil")
press("X")
app:lua([[
  assert(at.mode == "x" and at.anchor.line == "1" and at.anchor.byte == 0)
  assert(at.cursor.line == "3" and at.cursor.byte == 7)
]])
press("/two<Esc>X")
app:lua([[assert(at.mode == "x" and at.cursor.byte == 7 and at.anchor.line == "1")]])
press("y")
assert(app:inspect().clipboard == "row 1\nrow 2\nneedle o", app:inspect().clipboard)
press("gg/one<CR>0yn")
assert(app:inspect().clipboard == "needle ", app:inspect().clipboard)

press("gg/needle")
app:lua([[
  items[1].lines[2].text = "a needle arrived"
  doc:replace(items)
]])
press("<CR>")
at("text", "2", 2)
press("gg3j/row 5")
app:lua([[
  table.insert(items[1].lines, 1, { id = "zero", text = "prepended" })
  doc:replace(items)
]])
press("<Esc>")
at("text", "4", 0)
press("gg/<CR>")
at("text", "2", 2)

app:lua([[
  naive.keymap.set("n", "Q", function(ctx)
    local found = ctx.document:find("ROW 9", { case = "ignore" })
    assert(found.item == "text" and found.line == "9" and found.byte == 0 and found.end_byte == 5)
    assert(not ctx.document:find("ROW 9") and not ctx.document:find("ROW 9", { case = "match" }))
    assert(ctx.document:find("prepended", { from = found, wrap = false }) == nil)
    assert(ctx.document:find("prepended", { from = found }).wrapped)
    assert(ctx.document:find("prepended", { from = found, backward = true, wrap = false }))
    for _, bad in ipairs { "", "two\nlines" } do assert(not pcall(ctx.document.find, ctx.document, bad)) end
    assert(not pcall(ctx.document.find, ctx.document, "x", { case = "loud" }))
    assert(not pcall(ctx.document.find, ctx.document, "x", { count = 0 }))
    ctx.reader:move(found)
    ctx.reader:highlight("row", { style = "info", keep = true })
    handle, key = ctx, ctx.key
  end, { buffer = doc })
]])
press("ggQ")
at("text", "9", 0)
press("j")
app:lua([[
  assert(not pcall(handle.document.find, handle.document, "row"))
  assert(not ui.document_action("missing", error))
  naive.keymap.set("n", "/", function(ctx) taken = ctx.cursor.line end)
]])
press("/")
app:lua([[assert(taken == "10", tostring(taken)); taken = nil; naive.keymap.del("n", "/")]])
press("/")
app:lua([[assert(taken == nil, tostring(taken)); naive.keymap.set({ "n", "x", "o" }, "/", require("naive.search").forward, { default = true })]])
assert(not searching(), app:screen())
press("gg/zebra<CR>")
at("grid", "2", 6)

local pair = naive.headless.new { width = 100, height = 24 }
pair:open("/work/pair")
pair:feed("<Esc>")
pair:lua([[
  ui = naive.ui
  local res = naive.resources.create { render = function() end }
  shared = naive.buffers.get_or_create(res, "shared")
  local lines = {}
  for i = 1, 50 do lines[i] = { id = tostring(i), text = (i % 10 == 0 and "alpha " or i % 7 == 0 and "omega " or "") .. i } end
  shared:replace { { id = "log", lines = lines } }
  naive.keymap.set("n", "X", function(ctx) at = ctx end, { buffer = shared })
  ui.root(function()
    return ui.row {
      ui.document { key = "left", buffer = shared, width = 50 },
      ui.document { key = "right", buffer = shared },
    }
  end)
]])
pair:click(5, 0)
press("/alpha<CR>", pair)
at("log", "10", 0, pair)
pair:click(60, 0)
press("n", pair)
assert(pair:screen():find("No previous search", 1, true), pair:screen())
at("log", "1", 0, pair)
press("?omega<CR>", pair)
at("log", "49", 0, pair)
press("n", pair)
at("log", "42", 0, pair)
pair:click(5, 0)
press("n", pair)
at("log", "10", 0, pair)
pair:lua([[assert(at.mount == "left")]])

local live = naive.headless.new { width = 60, height = 12 }
live:open("/work/live")
live:feed("<Esc>")
live:lua([[
  local res = naive.resources.create { render = function() end }
  log = naive.buffers.get_or_create(res, "log")
  lines = {}
  function grow(count)
    for _ = 1, count do lines[#lines + 1] = { id = tostring(#lines + 1), text = "output " .. #lines + 1 } end
    log:replace { { id = "log", lines = lines } }
  end
  grow(40)
  naive.ui.root(function() return naive.ui.document { key = "root", buffer = log, follow = true } end)
]])
press("/output 2", live)
assert(not live:screen():find("output 40", 1, true), live:screen())
live:lua("grow(5)")
press("<Esc>", live)
assert(live:screen():find("output 45", 1, true), "Esc resumes following " .. live:screen())
live:lua("grow(5)")
live:wait(20)
assert(live:screen():find("output 50", 1, true), live:screen())
press("/output 2<CR>", live)
live:lua("grow(5)")
live:wait(20)
assert(not live:screen():find("output 55", 1, true), live:screen())

local waiting = naive.headless.new { width = 120, height = 24 }
waiting:open("/work/waiting")
waiting:submit("Run the checks")
waiting:notify("approval", { session = 1, text = "Run tests?" })
waiting:feed("<Esc>")
waiting:lua([[
  local res = naive.resources.create {
    render = function(win) return naive.ui.document { key = "body", buffer = win.primary } end,
  }
  notes = naive.buffers.get_or_create(res, "notes")
  notes:replace { { id = "a", lines = { { id = "1", text = "alpha" }, { id = "2", text = "beta" } } } }
  naive.windows.open(notes, { split = "right" })
]])
local function requests()
  return waiting:lua("=#naive.requests.list()")
end
assert(requests() == "1", requests())
press("n", waiting)
press("/beta<CR>nNvnn<Esc>", waiting)
assert(requests() == "1", "searching must not answer a request")
press("<Esc>n", waiting)
assert(requests() == "1", "history search must not answer a request")
press("gan", waiting)
assert(requests() == "0", waiting:screen())
