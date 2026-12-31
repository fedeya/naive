local function surface(opts)
  local client = naive.headless.new(opts)
  return client
end

local app = surface({ width = 100, height = 26 })

local function find(text)
  local y = 0
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    local at = line:find(text, 1, true)
    if at then return utf8.len(line:sub(1, at - 1)), y end
    y = y + 1
  end
  error("missing " .. text .. "\n" .. app:screen())
end

local function copied()
  app:wait(20)
  return app:inspect().clipboard
end

local function select(from, to)
  local x, y = find(from)
  local tx, ty = find(to)
  app:drag(x, y, tx + utf8.len(to) - 1, ty)
  return copied()
end

local function mouse(kind, x, y)
  app:input({ Mouse = { kind = { [kind] = "Left" }, column = x, row = y, modifiers = "" } })
end

local function eq(expected, actual)
  assert(expected == actual, ("expected %q, got %q"):format(tostring(expected), tostring(actual)))
end

app:open("/work/beta")
app:submit("Review this diff")
app:notify("reply", { session = 1, text = [[
All tests passed. This paragraph is deliberately long so that it wraps around the edge of the conversation pane at least once.

- first item
- second item

```sh
cargo test --workspace
./deploy --now
```

```make
build:
	cargo build	--release
```

See https://example.test/page now.]] })

eq("deliberately long so that it wraps around", select("deliberately", "around"))
assert(app:screen():find("Copied", 1, true))
eq("- first item\n- second item", select("• first", "second item"))
eq("first item", select("first item", "first item"))
eq("cargo test --workspace\n./deploy --now", select("cargo test", "--now"))

eq("build:\n\tcargo build\t--release", select("build:", "--release"))

app:lua("naive.transcript.on_click = function(value) clicked = value end")
eq("https://example.test/page", select("https://example", "/page"))
eq("nil", app:lua("=clicked"))
app:click(find("example.test"))
assert(app:lua("=clicked"):find("https://example.test/page", 1, true))

local x, y = find("cargo test")
mouse("Down", x, y)
mouse("Drag", x + 4, y)
app:feed("<Esc>")
mouse("Up", x + 4, y)
eq("https://example.test/page", copied())

app:feed("yia")
assert(copied():find("\n\tcargo build\t--release", 1, true))
local answer = copied()
app:feed('"ayip')
eq(answer, copied())
app:lua([[assert(naive.registers.get("a").text == "Review this diff")]])
app:feed("i")
app:type("one two")
app:feed("<Esc>0dw")
eq(answer, copied())
app:feed("yiw")
eq("two", copied())
app:feed("dd")
app:click(find("All tests"))

app:lua([[
  naive.scope("clipboard", { clear = true }):on(naive.registers.yank, function(event)
    naive.clipboard.write("<" .. event.text .. ">")
  end)
]])
eq("<cargo>", select("cargo", "cargo"))
app:lua("naive.try_action(function() naive.clipboard.write('lost') error('failed') end)")
eq("<cargo>", copied())

app:submit("Continue")
x, y = find("cargo test")
mouse("Down", x, y)
mouse("Drag", x + 4, y)
app:notify("reply", { session = 1, text = ("filler\n\n"):rep(30) })
assert(not app:screen():find("cargo test",1,true))
app:lua([[naive.clipboard.write("unchanged")]])
mouse("Up", x + 4, y)
eq("unchanged", copied())
assert(not app:screen():find("cargo test", 1, true))

app = naive.headless.new({ width = 60, height = 24 })
app:lua('require("naive.defaults").setup { sidebar = false }')
app:open("/work/selection")
app:submit("Compare")
local prose = "The document owns this line of text."
app:notify("reply", { session = 1, text = "Start here\n\n" .. prose .. "\n\nStop here" })
local left, line = find(prose)
app:lua(([[
  local ui = naive.ui
  function hint(y, x, text)
    return ui.float { focusable = false, x = x, y = y, width = #text, height = 1, view = ui.text(text) }
  end
  close1 = hint(%d, 7, "First hint")
  close2 = hint(%d, 13, "Second hint")
]]):format(line, line))
find("First Second hint")
mouse("Down", left, line)
app:lua("close2(); close1()")
mouse("Drag", left + #prose - 1, line)
mouse("Up", left + #prose - 1, line)
eq(prose, copied())

app:lua([[
  local ui = naive.ui
  ui.float { x = 3, y = 4, width = 33, height = 3, view = ui.text { "Dialog start", "Dialog content", "Dialog end" } }
  hint(5, 8, "Top hint")
]])
find("Top hint")
eq("Dialog start\nDialog content\nDialog end", select("Dialog start", "Dialog end"))

app = naive.headless.new({ width = 32, height = 24 })
app:lua('require("naive.defaults").setup { sidebar = false }')
app:open("/work/notifications")
app:submit("Compare")
app:notify("reply", { session = 1, text = [[
| ID | Description |
|----|-------------|
| 10 | abcd |
| 20 | efgh |
| 30 | ijkl |]] })
app:lua([[for i = 1, 3 do naive.notify("Build finished", { kind = "error" }) end]])
app:wait(35)
find("Desc ! Build")
eq("ID\tDescription\n10\tabcd\n20\tefgh\n30\tijkl", select("ID", "ijkl"))

app = surface({ width = 91, height = 24 })
app:open("/work/gamma")
app:submit("Compare")
app:notify("reply", { session = 1, text = [[
Before.

| File | Why it matters | Lines |
|---|---|--:|
| `markdown.rs` | Lays out replies while they arrive, and tables with them | 824 |
| `html.rs` | | 635 |

After.]] })
assert(app:screen():find("│ arrive, and tables", 1, true), app:screen())
eq(
  "Before.\nFile\tWhy it matters\tLines\n"
    .. "markdown.rs\tLays out replies while they arrive, and tables with them\t824\n"
    .. "html.rs\t\t635\nAfter.",
  select("Before", "After.")
)
eq("markdown.rs\tLays out replies while they", select("markdown.rs", "while they"))
eq("out replies", select("out", "replies"))
eq("Lays out replies while they arrive, and tables with them", select("Lays", "with them"))
eq("File\tWhy it matters\tLines\nmarkdown.rs\tLays out replies while they arrive, and tables with them\t824\nhtml.rs", select("File", "html.rs"))
eq("824\nhtml.rs\t\t635", select("824", "635"))

app = surface({ width = 80, height = 34 })
app:lua('require("naive.defaults").setup { sidebar = false }')
app:lua("naive.transcript.on_click = function(value) clicked = value end")
app:open("/work/delta")
app:submit("Compare")
app:notify("reply", { session = 1, text = [[
Before.

| Name | Notes | Count |
|---|---|--:|
| alpha | see [the guide](https://example.test/guide) and  more | 1 |
| | superlongidentifierhere | 22 |
| omega | done | |

A paragraph that wraps in a narrow window. After.]] })
local drags = {
  { "alpha", "more", "alpha\tsee the guide and  more" },
  { "guide", "tifierhere", "guide and  more\t1\n\tsuperlongidentifierhere" },
  { "alpha", "22", "alpha\tsee the guide and  more\t1\n\tsuperlongidentifierhere\t22" },
  { "alpha", "omega", "alpha\tsee the guide and  more\t1\n\tsuperlongidentifierhere\t22\nomega" },
  { "more", "omega", "more\t1\n\tsuperlongidentifierhere\t22\nomega" },
}
local function back(from, to)
  local fx, fy = find(from)
  local tx, ty = find(to)
  app:drag(tx + utf8.len(to) - 1, ty, fx, fy)
  return copied()
end
for _, width in ipairs({ 80, 29, 52, 80 }) do
  app:resize(width, 34)
  assert((app:screen():find("┌", 1, true) ~= nil) == (width > 29), app:screen())
  for _, drag in ipairs(drags) do
    eq(drag[3], select(drag[1], drag[2]))
    eq(drag[3], back(drag[1], drag[2]))
  end
  eq("A paragraph that wraps in a narrow window.", select("A paragraph", "window."))
  app:lua("clicked = nil")
  select("the guide", "the guide")
  eq("nil", app:lua("=clicked"))
  app:click(find("the guide"))
  assert(app:lua("=clicked"):find("https://example.test/guide", 1, true))
end
app:resize(29, 34)
assert(app:screen():find("Name: alpha", 1, true), app:screen())
eq("alpha\tsee the guide", select("Name: alpha", "the guide"))
eq(
  "alpha\tsee the guide and  more\t1\n\tsuperlongidentifierhere\t22\nomega\tdone\t\n"
    .. "A paragraph that wraps in a narrow window. After.",
  select("Name: alpha", "After.")
)

app = naive.headless.new({ width = 32, height = 18 })
app:open("/work/source")
app:feed("<Esc>")
app:lua([[
  local ui = naive.ui
  local res = naive.resources.create { render = function() end }
  doc = naive.buffers.get_or_create(res, "report")
  local guide = ui.span("│ ", "muted")
  local photo = { width = 2, height = 1, columns = 2, rows = 1, rgba = "/wAA/wAA//8=" }
  local marker = { open = ui.span("▾ ", "muted"), closed = ui.span("▸ ", "muted") }
  doc:replace {
    { id = "section", marker = marker, lines = {
      { id = "intro", text = "Café 界🍊 é wrapped across the next row", prefix = guide, continuation = guide },
      { id = "rule", text = "", fill = ui.span("─", "muted") },
      { id = "before", text = "Before" },
      { id = "picture", media = {width_px=2, height_px=1, max_rows=4, alt="ALT"} },
    } },
    { id = "end", marker = marker, folded = true, lines = {
      { id = "last", text = "After" }, { id = "hidden", text = "hidden" },
    } },
  }
  local function decorate(pos, width, cell)
    if pos.row_index then return ui.image_rows(photo, width, 4, cell)[pos.row_index] end
    return {suffix = ui.span("!", "muted")}
  end
  naive.keymap.set("n", "<CR>", function(ctx) clicked = ctx.target.line end, { buffer = doc, target = "item" })
  naive.keymap.set({ "n", "x" }, "X", function(ctx)
    position = { mode = ctx.mode, line = ctx.cursor.line, anchor = ctx.anchor, shape = ctx.shape }
  end, { buffer = doc })
  ui.root(function() return ui.document {key="report", buffer=doc, decorate=decorate, activate_on_click=true} end)
]])
local _, bottom = find("After")
local source = "Café 界🍊 é wrapped across the next row\n\nBefore\nALT\nAfter"
app:click(4, bottom)
app:lua('assert(clicked == "last"); clicked = nil')
app:feed("gg0vG$y")
eq(source, copied())
local function normal(line)
  app:lua("position = nil")
  app:feed("X")
  app:lua(([[
    assert(position.mode == "n" and not position.anchor and not position.shape)
    assert(position.line == %q and not naive.ui.cursor().anchor)
  ]]):format(line))
end
local function copied_drag(text, line)
  eq(text, copied())
  app:lua(([[
    assert(not clicked)
    local value = naive.registers.get()
    assert(value.kind == "character" and value.text == %q)
  ]]):format(text))
  normal(line)
end
app:drag(0, 0, 25, bottom)
copied_drag(source, "last")
app:feed("k")
normal("picture")
app:feed("j")
normal("last")
local _, before = find("Before")
app:click(4, before)
app:lua('assert(clicked == "before"); clicked = nil')
app:feed("gg0yiw")
eq("Café", copied())
app:drag(25, bottom, 0, 0)
copied_drag(source, "intro")
app:feed('0vG$o"ay')
app:lua(('assert(naive.registers.get("a").text == %q)'):format(source))
app:drag(0, before, 25, before)
copied_drag("Before", "before")
app:feed("0vjy")
eq("Before\nALT", copied())
app:drag(12, bottom - 1, 1, before + 1)
copied_drag("ALT", "picture")
app:feed("gg05lv3ly")
local wide = "界🍊 é"
eq(wide, copied())
app:drag(10, 0, 14, 0)
copied_drag(wide, "intro")
app:drag(14, 0, 10, 0)
copied_drag(wide, "intro")
app:feed("05lv3l")
for _, cancel in ipairs({ "Escape", "FocusLost" }) do
  mouse("Down", 2, before)
  mouse("Drag", 6, before)
  if cancel == "Escape" then app:feed("<Esc>") else app:input("FocusLost") end
  mouse("Up", 6, before)
  eq(wide, copied())
  app:lua(([[
    assert(naive.ui.document_action(naive.ui.cursor().list,function(c) assert(c.anchor and c.reader:copy()==%q) end))
    assert(naive.registers.get().text == %q)
  ]]):format(wide, wide))
end
app:feed("<Esc>")
mouse("Down", 4, 0)
mouse("Drag", 7, before)
app:lua("assert(not naive.ui.cursor().anchor); naive.ui.redraw()")
eq(wide, copied())
mouse("Up", 7, before)
copied_drag(source:match("^(.-)\nALT"), "before")
mouse("Down", 4, 0)
mouse("Drag", 7, 0)
app:lua([[doc:replace { { id="section", lines={ {id="intro", text="changed"} } } }]])
mouse("Up", 7, 0)
eq(source:match("^(.-)\nALT"), copied())
app:lua("assert(not naive.ui.cursor().anchor)")
app:lua([[
  naive.ui.float { focusable = false, x = 2, y = 0, width = 3, height = 1, view = naive.ui.text("XXX") }
]])
find("XXX")
app:drag(0, 0, 6, 0)
copied_drag("changed", "intro")

app = naive.headless.new({ width = 48, height = 12 })
app:open("/work/space")
app:feed("<Esc>")
app:lua([[
  local ui = naive.ui
  local res = naive.resources.create { render = function() end }
  local doc = naive.buffers.get_or_create(res, "short")
  doc:replace {
    { id = "short", lines = {
      { id = "first", text = "PRECIOUS" },
      { id = "second", text = "line" },
      { id = "blank", text = "" },
      { id = "last", text = "end" },
    } },
  }
  ui.root(function() return ui.document { key = "short", buffer = doc } end)
]])
app:feed("gg0v$y")
eq("PRECIOUS", copied())
local function empty_drag(x, y, tx, ty)
  app:drag(x, y, tx, ty)
  eq("PRECIOUS", copied())
  app:lua('assert(not naive.ui.cursor().anchor and naive.registers.get().text == "PRECIOUS")')
end
empty_drag(0, 5, 1, 5)
empty_drag(7, 1, 4, 1)
empty_drag(4, 3, 6, 6)
empty_drag(0, 2, 3, 2)
app:drag(3, 1, 0, 3)
eq("e\n\ne", copied())
app:lua("assert(not naive.ui.cursor().anchor)")

local function background(x, y)
  for col, row, _, _, bg in app:cells() do
    if col == x and row == y then return bg end
  end
  error("missing cell")
end
app:drag(0, 1, 3, 1)
eq("line", copied())
app:lua("assert(not naive.ui.cursor().anchor)")
eq(background(6, 1), background(0, 1))
app:feed("0v$")
local selected, plain = background(0, 1), background(6, 1)
assert(plain ~= selected)
mouse("Down", 0, 3)
eq(selected, background(0, 1))
mouse("Drag", 2, 3)
eq(plain, background(0, 1))
eq(plain, background(3, 1))
eq(selected, background(0, 3))
app:feed("<Esc>")
mouse("Up", 2, 3)
eq(selected, background(0, 1))
eq(plain, background(0, 3))
eq("line", copied())
app:drag(0, 3, 2, 3)
eq("end", copied())
app:lua("assert(not naive.ui.cursor().anchor)")
eq(plain, background(0, 1))
eq(plain, background(0, 3))

app = naive.headless.new({ width = 120, height = 24 })
app:open("/work/focus")
app:feed("<Esc>")
app:lua([[
  local res = naive.resources.create {
    render = function(win) return naive.ui.document { key = "notes", buffer = win.primary } end,
  }
  local notes = naive.buffers.get_or_create(res, "notes")
  notes:replace { { id = "a", lines = { { id = "title", text = "Drag here" } } } }
  previous = naive.windows.current().id
  naive.windows.open(notes, { split = "right" })
]])
app:lua([[
  target = naive.windows.current().id
  naive.windows.focus(previous)
  local emit = naive.registers.yank.emit
  naive.registers.yank.emit = function(stream, event)
    emitted = naive.windows.current().id
    return emit(stream, event)
  end
  naive.registers.yank:on(function() delivered = naive.windows.current().id end)
]])
app:lua("assert(previous ~= target and naive.windows.current().id == previous)")
local dx, dy = find("Drag here")
app:drag(dx + 12, dy, dx + 14, dy)
app:lua("assert(naive.windows.current().id == previous and not emitted)")
eq("Drag", select("Drag here", "Drag"))
app:lua("assert(emitted == target and delivered == target, tostring(emitted)..'/'..tostring(delivered)..' vs '..target)")

app = naive.headless.new({ width = 48, height = 12 })
app:open("/work/stream")
app:feed("<Esc>")
app:lua([[
  local res = naive.resources.create { render = function() end }
  doc = naive.buffers.get_or_create(res, "stream")
  function item(i, value)
    return { id=tostring(i), lines={{id="line",text=value}} }
  end
  doc:replace { item(10,"steady"), item(11,"middle"), item(12,"tail") }
  naive.ui.root(function() return naive.ui.document {key="stream", buffer=doc, cursorline=highlight} end)
]])
local initial = background(0, 0)
assert(initial ~= background(1, 0))
eq(background(1, 1), background(1, 0))
mouse("Down", 0, 0)
mouse("Drag", 5, 0)
for i = 1, 10 do
  app:lua(('assert(doc:patch(doc.revision, {updated={item(12,"tail%d")}}))'):format(i))
end
mouse("Up", 5, 0)
eq("steady", copied())
for _, i in ipairs({10, 11}) do
  mouse("Down", 1, 0)
  mouse("Drag", 2, 2)
  app:lua(('assert(doc:patch(doc.revision, {updated={item(%d,"edited")}}))'):format(i))
  mouse("Up", 2, 2)
  eq("steady", copied())
end
mouse("Down", 1, 0)
mouse("Drag", 3, 0)
app:lua([[
  local changed = item(10, "edited")
  changed.lines[1].version = 2
  assert(doc:patch(doc.revision, {updated={changed}}))
]])
mouse("Up", 3, 0)
eq("steady", copied())
mouse("Down", 1, 0)
mouse("Drag", 3, 0)
app:resize(42, 12)
mouse("Up", 3, 0)
eq("steady", copied())
app:resize(48, 12)
app:lua("highlight = true; naive.ui.redraw()")
app:feed("gg0")
local cursor, current = background(0, 0), background(1, 0)
eq(initial, cursor)
assert(cursor ~= current and current ~= background(1, 1))
app:feed("l")
eq(current, background(0, 0))
eq(cursor, background(1, 0))
app:lua("highlight = false; naive.ui.redraw()")
eq(cursor, background(1, 0))
eq(background(1, 1), background(0, 0))

app:lua([[
  local ui = naive.ui
  links, enters = {}, 0
  doc:replace {
    {id="intro",lines={{id="title",prefix={text="> "},spans={
      {text="a "},{text="界path",action="src/a.lua"},{text=" end"},
    }}}},
    {id="image",lines={{id="photo",media={
      width_px=30,height_px=30,max_rows=2,max_columns=4,column=3,alt="photo",action="image.png",
    }}}},
  }
  naive.keymap.set("n","<CR>",function() enters=enters+1 end,{buffer=doc,target="item"})
  ui.root(function() return ui.document {
    key="stream",buffer=doc,activate_on_click=true,
    on_link=function(value) links[#links+1]=value end,
  } end)
  stream=naive.buffers.markdown{prefix="answer:",width=48}
  function drain()
    local ops,done=stream:poll(2)
    if ops then assert(doc:patch(doc.revision,ops)) end
    return done
  end
]])
app:click(5, 0)
app:click(10, 0)
app:click(3, 1)
app:feed("<CR>")
app:lua([[assert(#links==2 and links[1]=="src/a.lua" and links[2]=="image.png" and enters==2)]])
local function drain()
  for _ = 1, 200 do
    if app:lua("=drain()") == "true" then return end
    app:wait(10)
  end
  error("stream did not finish")
end
app:lua([[stream:append("Read [docs](help.md) here\n\n|[one][r]|\n|---|\n|two|\n\n")]])
drain()
find("docs")
app:lua([[stream:append("[r]: https://x\n\n" .. ("data "):rep(20000) .. "final")]])
find("docs")
drain()
local x, y = find("docs")
app:click(x + 3, y)
app:drag(x, y, x + 3, y)
eq("docs", copied())
app:lua([[assert(#links==3 and links[3]=="help.md" and enters==2)]])
x, y = find("one")
app:click(x, y)
app:drag(x, y, x + 2, y)
eq("one", copied())
app:lua([[assert(#links==4 and links[4]=="https://x" and enters==2)
  stream:close()
  assert(not pcall(stream.append,stream,"late"))
]])
app:feed("Gk$")
find("final")
app:feed("yy")
app:lua([[assert(naive.registers.get().text == ("data "):rep(20000) .. "final")]])

app:lua([[
  links, enters = {}, 0
  function linked(value)
    return {id="10", lines={{id="link", spans={{text="guide",action=value}}}}}
  end
  doc:replace {linked("help"),item(12,"tail")}
]])
app:feed("gg")
for i = 1, 10 do
  mouse("Down", 3, 0)
  app:lua(('assert(doc:patch(doc.revision, {updated={item(12,"tail%d")}}))'):format(i))
  mouse("Up", 3, 0)
end
eq("10", app:lua("=#links"))
app:lua([[for _,value in ipairs(links) do assert(value=="help") end]])
mouse("Down", 3, 0)
app:lua([[doc:patch(doc.revision, {updated={linked("other")}})]])
mouse("Up", 3, 0)
mouse("Down", 3, 0)
app:lua([[doc:patch(doc.revision, {moved={{id="10",index=2}}})]])
mouse("Up", 3, 0)
app:lua("assert(#links==10 and enters==0)")

app:resize(28, 16)
app:lua([[
  doc:replace {item(1, "start")}
  stream=naive.buffers.markdown{prefix="outline:",width=28}
  stream:append("# T\n\nUno.\n\nDos.\n\n- one two three four five six seven\n\n> one two three four five eight nine")
]])
drain()
app:feed("gg")
local _, uno = find("Uno.")
local _, dos = find("Dos.")
eq(2, dos - uno)
local indent = find("six")
eq(2, indent)
find("▎ eight")
app:lua("stream:resize(48)")
app:resize(48, 16)
drain()
find("• one two three four five six seven")
find("▎ one two three four five eight nine")
app:lua("stream:close()")
app:resize(44, 9)
app:lua([[
  doc:replace {item(1,"start")}
  stream=naive.buffers.markdown{prefix="scroll:",width=44}
  stream:append("a\n\nb\n\nc\n\ndelta\n\ne\n\nf\n\ng\n\nh\n\ni\n\nj\n\nk")
]])
drain()
app:feed("gg")
app:scroll(3, 4, "down")
app:scroll(3, 4, "down")
local function check_gap()
  local x, y = find("delta")
  eq(0, x)
  eq(1, y)
end
check_gap()
app:lua("naive.ui.redraw()")
check_gap()
app:lua([[stream:append(" tail")]])
drain()
check_gap()
app:lua("stream:close()")
