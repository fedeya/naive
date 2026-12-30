local app = naive.headless.new { width = 146, height = 27 }
app:open("/work/reports")
app:feed("<Esc><leader>D")
app:lua([[
  local win = naive.windows.current()
  assert(win.floating and win.primary.key == "list")
  first, list = win.id, win.primary
  function check(id, item, line, anchor)
    local win = naive.windows.current()
    assert(win.id == id and win.primary == list)
    local selection = naive.ui.document_state(naive.ui.cursor().list)
    local at = selection.cursor
    assert(at.item == item and at.line == line, at.item .. "/" .. at.line)
    assert((selection.anchor and selection.anchor.line) == anchor)
  end
  check(first, "d7", "title")
]])
local function check_drag()
  local frame = app:inspect()
  local x, y
  for _, window in ipairs(frame.windows) do
    if window.id == frame.focused then x, y = table.unpack(window.bounds) end
  end
  app:feed("0lv$y")
  app:wait(20)
  local title = app:inspect().clipboard
  assert(title == "Keep the export?")
  for _, pair in ipairs({ { x + 1, x + #title }, { x + #title, x + 1 } }) do
    app:feed("j0yiw")
    app:wait(20)
    assert(app:inspect().clipboard ~= title)
    app:drag(pair[1], y, pair[2], y)
    app:wait(20)
    assert(app:inspect().clipboard == title)
    app:lua([[check(first, "d7", "title")]])
    app:feed("j")
    app:lua([[check(first, "d7", "summary")]])
    app:feed("k0")
    app:lua([[check(first, "d7", "title")]])
  end
end
check_drag()
app:feed("jjvjs")
app:resize(90, 21)
app:lua([[
  assert(not naive.windows.current().floating)
  check(first, "d9", "summary", "title")
]])
app:feed("m")
app:lua([[
  assert(naive.windows.current().zoomed)
  check(first, "d9", "summary", "title")
]])
app:feed("<Esc>zar")
app:lua([[check(first, "d9", "title")]])
app:resize(160, 30)
app:feed("<leader>D")
app:lua([[
  second = naive.windows.current().id
  assert(second ~= first)
  check(second, "d18", "title")
]])
app:feed("jjjjj")
app:lua([[check(second, "d9", "summary")]])
app:feed("r<CR>")
app:lua([[assert(naive.windows.current().primary.key == "detail/d9")]])
app:feed("q")
app:lua([[check(second, "d9", "summary")]])
app:feed("q")
app:lua([[check(first, "d9", "title")]])
app:feed("j")
app:lua([[check(first, "d12", "title")]])
app:feed("k<CR>")
app:lua([[assert(naive.windows.current().primary.key == "detail/d9")]])

local slots = naive.headless.new { width = 140, height = 25 }
slots:open("/work/test")
slots:feed("<Esc>")
slots:lua([[
  local ui = naive.ui
  local root = ui.root()
  local function body(key, buf) return ui.document { key = key, buffer = buf } end
  owner = naive.resources.create {
    render = function()
      local a, b = body("a", switch and other or shared), body("b", shared)
      return ui.row { reversed and b or a, reversed and a or b }
    end,
  }
  shared = naive.buffers.get_or_create(owner, "all")
  assert(naive.buffers.get_or_create(owner, "all") == shared)
  other = naive.buffers.get_or_create(owner, "subset")
  local function item(n) return { id = "i"..n, lines = { { id = "text", text = "Line "..n } } } end
  local items = {}
  for n = 1, 100 do items[n] = item(n) end
  shared:replace(items)
  other:replace { item(100) }
  assert(not pcall(shared.replace, shared, { item(1), item(1) }) and shared.revision == 1)
  items[1].lines[1].text = "mutated"
  ui.root(function(ctx)
    return ui.row { ui.document { key = "outside", buffer = shared, width = 18 }, root(ctx) }
  end)
  naive.keymap.set("n", "X", function(ctx)
    last = { ctx.host, ctx.mount, ctx.target.item, ctx.top.item }
  end, { buffer = shared, target = "item" })
]])
slots:click(2, 2)
slots:feed("X")
slots:lua([[
  assert(last[1] == "root" and last[2] == "outside" and last[3] == "i3")
  naive.windows.open(shared, { maximized = true })
]])
slots:feed("jX")
slots:lua([[
  win = naive.windows.current().id
  assert(last[1] == win and last[2] == "a" and last[3] == "i2")
]])
slots:feed("<C-l><C-d>X")
slots:lua([[
  assert(last[1] == win and last[2] == "b" and last[3] ~= "i2")
  page, reversed = last[3], true
]])
slots:feed("X")
slots:lua([[assert(last[2] == "b" and last[3] == page); switch = true]])
slots:feed("<C-l>")
slots:lua([[assert(naive.ui.document_state(naive.ui.cursor().list).cursor.item == "i100"); switch = false]])
slots:feed("X")
slots:lua([[assert(last[2] == "a" and last[3] == "i2")]])
slots:feed("GX")
slots:lua([[assert(last[3] == "i100"); top = last[4] ]])
slots:resize(130, 25)
slots:feed("X")
slots:lua([[assert(last[4] == top); naive.windows.close(win)]])
slots:click(2, 2)
slots:feed("X")
slots:lua([[assert(last[1] == "root" and last[3] == "i3")]])

for _, failure in ipairs { "Duplicate", "bad row" } do
  local client = naive.headless.new { width = 130, height = 22 }
  client:open("/work/example")
  client:feed("<Esc>")
  client:lua([[
    local ui = naive.ui
    disposed, calls, weak = 0, 0, setmetatable({}, { __mode = "v" })
    function create()
      return naive.resources.get_or_create {
        uri = "example://inbox", scope = "client",
        render = function(win) return ui.document { key = "body", buffer = win.primary } end,
      }
    end
    resource = create()
    resource:on("dispose", function() disposed = disposed + 1 end)
    buffer = naive.buffers.get_or_create(resource, "list")
    buffer:replace { { id = "one", lines = { { id = "title", text = "Decision one" } } } }
    local function action() calls = calls + 1 end
    weak.action = action
    naive.keymap.set("n", "X", action, { buffer = buffer, target = "item" })
    naive.windows.open(buffer, { split = "right" })
  ]])
  client:feed("X")
  client:lua([[
    assert(calls == 1)
    first = naive.windows.current().id
    holder = naive.resources.create {
      render = function()
        local ui = naive.ui
        return ui.column {
          ui.document { key = "foreign", buffer = buffer },
          ui.document { key = failure == "Duplicate" and "foreign" or "footer", height = 1,
            buffer=buffer, decorate=function() assert(not failure,"bad row") end },
        }
      end,
    }
    naive.windows.open(holder, { tab = true })
  ]])
  client:wait(50)
  client:lua([[
    second = naive.windows.current().id
    assert(not naive.windows.visible(first))
    naive.windows.close(first)
  ]])
  client:wait(25)
  local function broken(code, expected)
    local ok, err = pcall(client.lua, client, code)
    assert(not ok and tostring(err):find(expected or failure, 1, true), tostring(err))
  end
  broken(([[
    assert(disposed == 0 and naive.resources.visible(resource))
    savedkey=naive.ui.cursor().list
    assert(naive.ui.document_action(savedkey,function(ctx)
      saved=ctx.document
      local a,z=saved:item_bounds("one")
      assert(saved:slice(a,z)=="Decision one")
    end))
    failure = %q
  ]]):format(failure))
  pcall(client.feed, client, "X")
  broken([[
    assert(not naive.ui.document_state(savedkey) and not pcall(saved.item_bounds,saved,'one'))
    assert(calls == 1 and disposed == 0)
  ]])
  client:lua("failure = nil")
  broken([[
    assert(not pcall(saved.item_bounds,saved,'one'))
    saved=nil
    naive.ui.compose = function() error("broken root") end
  ]], "broken root")
  broken("naive.windows.close(second)", "broken root")
  for _ = 1, 4 do pcall(client.wait, client, 10) end
  broken([[
    collectgarbage("collect")
    collectgarbage("collect")
    assert(disposed == 1 and not weak.action)
    assert(not pcall(buffer.replace, buffer, {}))
    assert(create() ~= resource)
  ]], "broken root")
end

local root = naive.headless.new { width = 100, height = 25 }
root:open("/work/cover")
root:feed("<Esc>")
root:lua([[
  local ui = naive.ui
  local spec = { uri = "reports://tests", render = function() error("root only") end }
  named = naive.resources.get_or_create(spec)
  anonymous = naive.resources.create(spec)
  disposed, hits = 0, 0
  local function document(resource)
    resource:on("dispose", function() disposed = disposed + 1 end)
    local b = naive.buffers.get_or_create(resource, "tests")
    local items = {}
    for i = 1, 40 do
      items[i] = { id = "i"..i, lines = { {id="title",text="Title "..i}, {id="body",text="More "..i} } }
    end
    b:replace(items)
    for _, key in ipairs { "<C-x>", "g<Tab>", "g<Down>" } do
      assert(not pcall(naive.keymap.set, "n", key, function() end, {buffer=b}))
    end
    naive.keymap.set("n", "<leader>Z", function() hits = hits + 1 end, {buffer=b})
    return b
  end
  a,b = document(named),document(anonymous)
  local original = ui.root()
  ui.root(function(ctx)
    if removed then return original(ctx) end
    assert(not layout_error, "layout failed")
    return ui.row {
      ui.document { key="a",buffer=a }, ui.document { key="b",buffer=b },
      ui.document { key="unrelated",width=10,buffer=a,decorate=function() assert(not row_error,"row failed") end },
    }
  end)
  function check()
    assert(disposed == 0)
    for _, k in ipairs {"a","b"} do
      local s = assert(ui.document_state(k))
      assert(s.cursor.item == "i15" and s.cursor.line == "title")
      assert(ui.document_action(k,function(ctx) assert(ctx.reader:folded("i15") and ctx.document:next_item(ctx.cursor,1).item=="i16") end))
    end
  end
]])
for _, x in ipairs { 2, 48 } do
  root:click(x, 2)
  root:feed("gg" .. string.rep("j",28) .. "za<leader>Z")
end
root:lua("check(); assert(hits == 2)")
root:resize(20, 6)
root:lua("assert(not naive.ui.document_state('a') and disposed == 0)")
root:resize(100, 25)
root:lua("check()")
for _, flag in ipairs { "layout_error", "row_error" } do
  local ok, err = pcall(root.lua, root, "assert(naive.ui.document_action('a',function(c) saved=c.document end)); "..flag.." = true")
  assert(not ok and tostring(err):find("failed"), tostring(err))
  pcall(root.feed, root, "<leader>Z")
  root:lua("assert(hits == 2 and not naive.ui.document_state('b') and not pcall(saved.item_bounds,saved,'one')); "..flag.." = false")
  root:lua("check(); assert(not pcall(saved.item_bounds,saved,'one'))")
end
root:lua("removed = true")
root:wait(50)
root:lua("assert(disposed == 2 and not pcall(a.replace, a, {}))")

app:feed("q")
app:lua([[
  check(first, "d9", "title")
  assert(not pcall(naive.windows.open, list, { tab = true, float = true }))
  detail = naive.buffers.get_or_create(list.resource, "detail/d7")
  naive.windows.set_resource(first, detail)
]])
app:lua([[
  local win = naive.windows.current()
  assert(win.id == first and win.primary == detail)
  naive.windows.set_resource(first, list)
]])
app:lua([[check(first, "d9", "title")]])

do
  local filtered = naive.headless.new { width = 80, height = 12 }
  filtered:open("/work/filtered")
  filtered:feed("<Esc>")
  filtered:lua([[
    local ui = naive.ui
    local resource = naive.resources.create { render = function() error("root") end }
    local doc = naive.buffers.get_or_create(resource, "sections")
    local function item(id, parent)
      return {id=id, parent=parent, lines={{id="text",text=id}}}
    end
    doc:replace({item("first"),item("section"),item("nested","section"),item("last")})
    ui.root(function() return ui.document {key="body", buffer=doc, filter=filter} end)
  ]])
  filtered:feed("ggVG")
  filtered:lua('assert(naive.ui.cursor().anchor); filter = function(id) return id ~= "section" end; naive.ui.redraw()')
  filtered:lua("assert(not naive.ui.cursor().anchor)")
  filtered:feed("<Esc>ggVGy")
  filtered:wait(20)
  assert(filtered:inspect().clipboard == "first\nlast", filtered:inspect().clipboard)
end

local wheel = naive.headless.new { width = 80, height = 12 }
wheel:open("/work/wheel")
wheel:feed("<Esc>")
wheel:lua([[
  local ui = naive.ui
  local resource = naive.resources.create { render = function() error("root") end }
  doc = naive.buffers.get_or_create(resource, "wheel")
  local items = {}
  for i = 1, 100 do items[i] = { id="r"..i, lines={{id="text",text="Row "..i}} } end
  doc:replace(items)
  ui.root(function() return ui.document {key="body", buffer=doc} end)
  naive.keymap.set("n", "<CR>", function(ctx) normal = ctx.target.item end, {buffer=doc,target="item"})
  naive.keymap.set({"n","x"}, "X", function(ctx)
    top, cursor, anchor = ctx.top.item, ctx.cursor.item, ctx.anchor and ctx.anchor.item
  end, {buffer=doc})
]])
wheel:feed("Vjj<CR>X")
wheel:lua([[
  assert(not normal and cursor=="r3" and anchor=="r1")
  naive.keymap.set("x","<CR>",function(ctx) visual=ctx.cursor.item end,{buffer=doc})
]])
wheel:feed("<CR>")
wheel:lua([[assert(not normal and visual=="r3")]])
for i = 1, 6 do wheel:scroll(2, 2, "down") end
wheel:feed("X")
wheel:lua([[
  assert(tonumber(top:sub(2)) > 3 and cursor=="r3" and anchor=="r1")
  assert(naive.ui.document_action(naive.ui.cursor().list,function(c) assert(c.reader:copy() == "Row 1\nRow 2\nRow 3") end))
]])
wheel:feed("<Esc>gg")
wheel:scroll(2,2,"down")
wheel:feed("X<CR>")
wheel:lua([[assert(top ~= "r1" and cursor == top and normal == top and not anchor)]])

local layers = naive.headless.new { width = 142, height = 36 }
layers:open("/work/layers")
layers:feed("<Esc>")
layers:lua([[
  local ui = naive.ui
  resource = naive.resources.create {
    render = function(win)
      return ui.column {
        ui.text({ { ui.span("Title", "info") } }, { height = 1 }),
        ui.document { key="body",buffer=win.primary },
        ui.text({ { ui.span("Footer", "muted") } }, { height = 1 }),
      }
    end,
  }
  list = naive.buffers.get_or_create(resource, "log")
  local rows = {}
  for i=1,100 do rows[i]={id="entry"..i,lines={{id="line",text="Event "..i}}} end
  list:replace(rows)
  naive.windows.open(list, {maximized=true})
]])
local function bounds()
  local frame = layers:inspect()
  for _, w in ipairs(frame.windows) do
    if w.id == frame.focused then return table.unpack(w.bounds) end
  end
  error("missing focused reader")
end
local function background(x,y)
  for col,row,_,_,bg in layers:cells() do
    if col==x and row==y then return bg end
  end
end
local bx,by = bounds()
local bg = assert(background(bx+1,by+2))
layers:lua([[
  lower = naive.windows.current().id
  assert(naive.windows.current().zoomed)
  naive.windows.open(list, {float=true})
]])
local x,y,w,h = bounds()
local upper = layers:inspect().focused
assert(background(x+1,y+2) == bg)
for _, at in ipairs { {x,y-2}, {x,y-1}, {x,y+h}, {x,y+h+1}, {x-1,y}, {x+w,y} } do
  layers:scroll(at[1],at[2],"down")
  layers:click(at[1],at[2])
  assert(layers:inspect().focused == upper, layers:screen())
  layers:lua([[
    assert(naive.windows.current().floating)
    assert(naive.ui.document_state("@window:"..lower..":body").cursor.item=="entry1")
  ]])
end
layers:drag(x,y+1,x+4,y+1)
layers:wait(20)
assert(layers:inspect().clipboard == "Event")
layers:lua([[
  local s = naive.ui.document_state(naive.ui.cursor().list)
  assert(not s.anchor and naive.registers.get().text == "Event")
  assert(not naive.ui.document_state("@window:"..lower..":body").anchor)
]])
layers:lua([[upper = naive.windows.current().id; naive.windows.focus(lower)]])
layers:lua([[
  assert(naive.windows.get(upper).floating)
  naive.windows.close(upper)
]])
layers:lua([[
  assert(naive.windows.current().id == lower and naive.windows.current().zoomed)
  naive.windows.open(list, {float=true})
]])
layers:lua([[upper = naive.windows.current().id; naive.windows.place(lower, {maximized=true})]])
layers:lua([[assert(not naive.windows.get(upper).floating and not naive.windows.get(upper).visible)]])

local wrap = naive.headless.new { width = 40, height = 10 }
wrap:open("/work/wrap")
wrap:feed("<Esc>")
wrap:lua([[
  local owner = naive.resources.create { render = function() error("root") end }
  local b = naive.buffers.get_or_create(owner, "wrapped")
  b:replace {
    { id = "a", lines = { { id = "text", text = ("界"):rep(600) } } },
    { id = "b", lines = { { id = "text", text = "Last" } } },
  }
  naive.ui.root(function() return naive.ui.document {key = "body", buffer = b} end)
  naive.keymap.set({"n","x"}, "X", function(ctx)
    top, cursor, anchor = ctx.top.byte, ctx.cursor.byte, ctx.anchor and ctx.anchor.byte
  end, { buffer = b })
]])
wrap:scroll(1, 1, "down")
wrap:feed("V<Down>X")
wrap:lua([[assert(top == 180 and cursor == 240 and anchor == 180)]])
wrap:resize(71, 10)
wrap:feed("X")
wrap:lua([[assert(cursor == 240 and anchor == 180)]])
wrap:resize(40, 10)
wrap:feed("X")
wrap:lua([[assert(top == 180 and cursor == 240 and anchor == 180)]])
wrap:feed("<Esc>gj")
wrap:lua([[assert(naive.ui.document_state(naive.ui.cursor().list).cursor.item == "b")]])
wrap:feed("gkX")
wrap:lua([[assert(cursor == 240 and not anchor)]])

local vim = naive.headless.new { width = 136, height = 28 }
vim:open("/work/reader")
vim:feed("<Esc><leader>D^viw")
vim:lua([[
  assert(naive.ui.document_action(naive.ui.cursor().list,function(c) assert(c.reader:copy() == "Keep") end))
  function expect_register(text, kind, name)
    local value = assert(naive.registers.get(name))
    assert(value.text == text and value.kind == kind, value.kind .. "/" .. value.text)
  end
]])
vim:feed('s"ay')
vim:lua([[
  assert(not naive.windows.current().floating)
  expect_register("Keep", "character", "a")
]])
vim:feed("wy$")
vim:lua([[expect_register("the export?", "character")]])
vim:feed('0^v3ly"ap')
vim:lua([[
  expect_register("Keep", "character")
  assert(naive.sessions.draft(1) == "", naive.sessions.draft(1))
  naive.scope("put", { clear = true }):hook(naive.registers.put, function(event)
    naive.sessions.set_draft(event.session, event.value.text, { undo = true })
  end)
]])
vim:feed('"ap')
vim:lua([[assert(naive.sessions.draft(1) == "Keep")]])
vim:feed("q")
vim:lua([[
  local resource = naive.resources.create {
    render = function(win) return naive.ui.document {key="words",buffer=win.primary} end,
  }
  words = naive.buffers.get_or_create(resource, "source")
  data = {
    {id="first",lines={{id="a",text="a\t界é👩‍💻 xyz"}, {id="b",text="1234567890"}}},
    {id="second",lines={{id="a",text="one two three four five six"}}},
  }
  for n=3,90 do data[n]={id=tostring(n),lines={{id="a",text="Entry "..n}}} end
  words:replace(data)
  naive.windows.open(words, {split="right"})
  naive.keymap.set({"n","x"}, "X", function(ctx) point = ctx end, {buffer=words})
]])
vim:feed("2lv2lX")
vim:lua([[assert(point.shape=="character" and point.anchor.byte==2 and point.cursor.byte==8)]])
vim:resize(94,18)
vim:feed("y")
vim:lua([[expect_register("界é👩‍💻", "character")]])
vim:feed("0l<C-v>jy")
vim:lua([[expect_register("\t\n234", "block")]])
vim:feed("gg0yf界")
vim:lua([[expect_register("a\t界","character")]])
vim:feed("yt界")
vim:lua([[expect_register("a\t","character")]])
vim:feed('3G"b2y2w')
vim:lua([[expect_register("one two three four ", "character", "b")]])
vim:feed("Gy$")
vim:lua([[expect_register("Entry 90","character")]])
vim:feed("ggVjy")
vim:lua([[expect_register("a\t界é👩‍💻 xyz\n1234567890","line")]])
vim:feed("3Gviw<Esc>yiw")
vim:lua([[expect_register("one","character")]])
vim:feed("vly")
vim:lua([[expect_register("on","character")]])
vim:feed("vy")
vim:lua([[expect_register("o","character")]])
vim:feed("y")
vim:lua([[data[2].lines[1].text="replacement"; words:replace(data)]])
vim:feed("w")
vim:lua([[expect_register("o","character")]])

vim:feed("gg0diwxiX")
vim:lua([[
  assert(point.cursor.byte == 0 and point.cursor.item == "first")
  expect_register("o","character")
]])
vim:feed("2lv")
vim:lua([[table.insert(data,1,table.remove(data)); words:replace(data)]])
vim:feed("X")
vim:lua([[
  assert(point.shape=="character" and point.cursor.byte==2)
  data[2].lines[1].text="new"
  words:replace(data)
]])
vim:feed("X")
vim:lua([[assert(not point.anchor and not point.shape)]])

wrap:feed("gg2jX")
wrap:lua([[assert(cursor==120)]])
wrap:resize(71,10)
wrap:feed("jX")
wrap:lua([[assert(cursor==225)]])
wrap:feed("kX")
wrap:lua([[assert(cursor==120)]])
wrap:feed("ygj")
wrap:lua([[assert(naive.registers.get().text == ("界"):rep(35))]])

local themes = naive.headless.new { width = 136, height = 28 }
themes:open("/work/colors")
local schemes = themes:lua([[
  local names = {}
  for name in pairs(require("naive.ui.schemes")) do names[#names + 1] = name end
  return table.concat(names, ",")
]])
local function title_cells()
  local frame = themes:inspect()
  for _, win in ipairs(frame.windows) do
    if win.id == frame.focused then
      local left, top = table.unpack(win.bounds)
      local cells = {}
      for x, y, symbol, fg, bg in themes:cells() do
        if y == top then cells[x - left] = { symbol, fg, bg } end
      end
      assert(cells[1][1] == "K" and cells[6][1] == "t", themes:screen())
      return cells
    end
  end
  error("missing Inbox")
end
themes:feed("<Esc>")
for name in schemes:gmatch("[%w%-]+") do
  local colors = themes:lua(([[
    naive.colorscheme(%q)
    local hl = naive.ui.highlight.get
    return table.concat({ hl("panel").bg, hl("line").fg, hl("text.selected").bg,
      hl("visual").fg, hl("accent").fg }, ",")
  ]]):format(name))
  local panel, line, selection, cursor, accent = colors:match("(#%x+),(#%x+),(#%x+),(#%x+),(#%x+)")
  themes:feed("<leader>D")
  local initial = title_cells()
  assert(initial[0][3] == cursor and initial[1][3] == line, name)
  themes:feed("^w")
  local row = title_cells()
  assert(row[1][3] == line and row[6][3] == cursor and row[7][3] == line, name)
  themes:feed("viw")
  row = title_cells()
  for _, x in ipairs { 1, 5, 9, 10 } do
    assert(row[x][3] == line and row[x][2] == accent, name)
  end
  assert(row[6][3] == selection and row[7][3] == selection, name)
  assert(row[8][3] == cursor and row[8][2] == panel, name)
  themes:feed("<Esc>q")
end

vim:lua([[
  data = { { id = "words", lines = {
    { id = "a", text = "one two" }, { id = "b", text = "" },
    { id = "c", text = "three" }, { id = "d", text = "" },
  } } }
  words:replace(data)
]])
vim:feed("gg0jvyX")
vim:lua([[expect_register("\n", "character"); assert(not point.anchor and not point.shape)]])
vim:feed("ggvjy")
vim:lua([[expect_register("one two\n\n", "character")]])
vim:feed("GvyX")
vim:lua([[expect_register("", "character"); assert(not point.anchor and not point.shape)]])

vim:feed('gg0"ayiwy')
vim:lua([[words:replace(data)]])
vim:feed("iwX")
vim:lua([[assert(point.cursor.byte == 0); expect_register("one", "character")]])
vim:feed('"ay')
vim:lua([[data[1].lines[1].text = "new text"; words:replace(data)]])
vim:feed("i")
vim:lua([[words:replace(data)]])
vim:feed("wX")
vim:lua([[assert(point.cursor.byte == 0); expect_register("one", "character", "a")]])
vim:feed("wX")
vim:lua([[assert(point.cursor.byte == 4)]])
vim:feed("0y")
vim:lua([[words:replace(data)]])
vim:feed("i<Esc>wX")
vim:lua([[assert(point.cursor.byte == 4); expect_register("one", "character")]])
vim:feed("0y")
vim:lua([[words:replace(data)]])
vim:feed("<Esc>wX")
vim:lua([[assert(point.cursor.byte == 4); expect_register("one", "character")]])
vim:feed("0y")
vim:lua([[point = nil; words:replace(data)]])
vim:feed("X")
vim:lua([[assert(point.cursor.byte == 0)]])
vim:feed("y")
vim:lua([[naive.ui.redraw()]])
vim:feed("iw")
vim:lua([[expect_register("new", "character")]])

local function draft_with(text)
  local draft = naive.headless.new { width = 60, height = 20 }
  draft:open("/work/labels")
  draft:feed("<Esc>i")
  draft:input { Paste = text }
  draft:feed("<Esc>gg0")
  return draft
end

vim:lua([[
  data[1].lines = { { id = "a", text = "a b c" }, { id = "b", text = "a dzefzgh" } }
  words:replace(data)
]])
local search = draft_with("a b c\na dzefzgh")
for keys, char in pairs { ["fbfzj0;"] = "z", ["fbfzj$,"] = "z", ["fbtzj0;"] = "d", ["fbtzj$,"] = "g" } do
  for _, app in ipairs { vim, search } do
    app:feed("gg0" .. keys .. "vy")
    app:lua(("local r = naive.registers.get(); assert(r.text == %q, r.text)"):format(char))
  end
end

local links = "see x @[Review](session:0190aaaa-bbbb-cccc-dddd-eeeeffff0000) and then "
  .. "@[Plan](session:0190aaaa-bbbb-cccc-dddd-eeeeffff0001) end"
local tail = "second line\nthird"
local function check_draft(app, keys, expected)
  app:feed(keys)
  app:lua(("local s = naive.sessions.draft(1); assert(s == %q, s)"):format(expected))
end
local labels = draft_with(links .. "\n" .. tail)
assert(labels:screen():find("see x @Review and then @Plan end", 1, true))
check_draft(labels, "jrQ", links .. "\nQ" .. tail:sub(2))
check_draft(labels, "u2G0krQ", "Q" .. links:sub(2) .. "\n" .. tail)
check_draft(labels, "ugg0dgj", tail)
check_draft(labels, "u2G0dgk", tail)
local wrapped = draft_with(links .. ("x"):rep(80))
local first = assert(wrapped:screen():match("@Plan end(x+)"))
check_draft(wrapped, "jrQ", links .. first .. "Q" .. ("x"):rep(79 - #first))
check_draft(wrapped, "ugg0dgj", ("x"):rep(80 - #first))

local mention = "see x @[Review](session:0190aaaa-bbbb-cccc-dddd-eeeeffff0000)"
local inline = "@[Review](session:0190aaaa-bbbb-cccc-dddd-eeeeffff0000) tail words"
for _, case in ipairs {
  { mention .. "\nKEEP THIS\nlast", "vjjd", "EEP THIS\nlast" },
  { mention .. "\nKEEP THIS\nlast", "vjd" },
  { mention .. "\nKEEP THIS\nlast", "Vjd", "KEEP THIS\nlast" },
  { inline .. "\nKEEP THIS\nlast", "vjd" },
  { "first\n" .. inline .. "\nKEEP THIS\nlast", "vjjd" },
  { "first\n" .. inline .. "\nKEEP THIS\nlast", "2lvjjkd" },
} do
  local text, keys, expected = table.unpack(case)
  local app = draft_with(text)
  app:feed(keys)
  local changed = assert(load("return " .. app:lua("return naive.sessions.draft(1)")))()
  assert(changed ~= text and changed == (expected or changed), keys .. " gave " .. changed)
  local start = keys:match("^%d+l") or ""
  check_draft(app, "u", text)
  check_draft(app, "gg0" .. start .. ".", changed)
  check_draft(app, "u", text)
  check_draft(app, "gg0" .. keys, changed)
end

local paired = { "(界 (é)", "", "👩‍💻 end)", [=["one\"two"]=], "(missing" }
local source = table.concat(paired, "\n")
vim:lua(([[
  local lines = {}
  for text in (%q):gmatch("([^\n]*)\n") do
    lines[#lines + 1] = { id = tostring(#lines + 1), text = text }
  end
  words:replace { { id = "pairs", lines = lines } }
]]):format(source .. "\n"))
local edited = draft_with(source)
for _, client in ipairs { edited, vim } do
  local function yank(keys, expected)
    client:feed(keys)
    client:lua(("local r = naive.registers.get(); assert(r.text == %q, r.text)"):format(expected))
  end
  yank("gg0f(vi(y", "é")
  yank("gg0f)ya(", "(é)")
  yank("2G0yi(", "界 (é)\n\n👩‍💻 end")
  yank("3G$va(y", table.concat(paired, "\n", 1, 3))
  yank('4G0yi"', [=[one\"two]=])
  yank("5G0yi(", [=[one\"two]=])
end
check_draft(edited, "2G0di(", '()\n' .. paired[4] .. '\n(missing')
check_draft(edited, "u", source)

local function block_from_document(text, mark)
  local draft = draft_with(text)
  draft:lua(([[
    local resource = naive.resources.create {
      render = function(win) return naive.ui.document { key = "body", buffer = win.primary } end,
    }
    local buf = naive.buffers.get_or_create(resource, "sample")
    buf:replace { { id = "sample", lines = { { id = "mark", text = %q .. " other" } } } }
    naive.windows.open(buf, { split = "right" })
    naive.keymap.set("n", "q", function(ctx) naive.windows.close(ctx.window.id) end, { buffer = buf })
  ]]):format(mark))
  draft:feed("gg0<C-v>yq<Esc>i<Esc>gg0")
  return draft
end

local function check_register(client, text, kind)
  client:lua(([[
    local r = naive.registers.get()
    assert(r.text == %q and r.kind == %q, r.kind .. " " .. r.text)
  ]]):format(text, kind))
end

local accent = utf8.char(0x301)
local joined = "(" .. accent .. "keep)"
for _, put in ipairs { "p", "lP" } do
  local draft = block_from_document("(keep)", accent)
  check_register(draft, accent, "block")
  check_draft(draft, put, joined)
  for _, keys in ipairs { "di(", "yi(", "vi(<Esc>" } do
    check_draft(draft, keys, joined)
    check_register(draft, accent, "block")
  end
  check_draft(draft, "u", "(keep)")
  check_draft(draft, "<C-r>di(", joined)
  check_register(draft, accent, "block")
  check_draft(draft, "vi(y", joined)
  check_register(draft, "(" .. accent, "character")
  check_draft(draft, "x", "keep)")
end

local emoji = block_from_document("👩💻!", utf8.char(0x200d))
check_draft(emoji, "pvy", "👩‍💻!")
check_register(emoji, "👩‍💻", "character")
check_draft(emoji, "x", "!")

local replace = block_from_document("(xkeep)", accent)
check_draft(replace, "l<C-v>pdi(", joined)
check_register(replace, accent, "block")
check_draft(replace, "vy", joined)
check_register(replace, "(" .. accent, "character")
