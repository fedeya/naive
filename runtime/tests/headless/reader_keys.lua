local app = naive.headless.new { width = 100, height = 20 }
app:open("/work/reader")
app:feed("<Esc>")
app:lua([[
  local owner = naive.resources.create {
    render = function(win) return naive.ui.document { key = "reader", buffer = win.primary } end,
  }
  words = naive.buffers.get_or_create(owner, "source")
  words:replace {
    { id = "one", lines = { { id = "a", text = "one two" } } },
    { id = "two", lines = { { id = "a", text = "three four" } } },
  }
  naive.windows.open(words, { split = "right" })
  function bind(mode, keys, name)
    naive.keymap.set(mode, keys, function(ctx)
      hit = name or ctx.cursor.item .. ":" .. ctx.cursor.byte
    end, { buffer = words })
  end
  bind({"n", "x"}, "X")
  bind("n", "<leader>q", "local leader")
  bind("n", "gq", "local g")
  bind("x", "gx", "visual gx")
]])
local function expect(keys, result)
  app:lua("hit = nil")
  app:feed(keys)
  app:lua(("assert(hit == %q, %q .. tostring(hit))"):format(result, keys .. " got "))
end
expect(",q", "local leader")
expect(",g", "<leader>g")
expect("gq", "local g")
expect("gx", "gx")
expect("w", "w")
expect("za", "za")
expect("gjX", "two:0")
expect("gkX", "one:0")
expect("jX", "two:0")
expect("ggX", "one:0")
expect("vgx", "visual gx")
expect("e", "global visual e")
app:lua([[naive.keymap.del("x", "gx", { buffer = words })]])
expect("gx", "global visual gx")
expect("wX", "one:4")
app:feed("<Esc>")
app:lua([[
  bind("n", "w", "local w")
  bind("n", "gx", "local gx")
]])
expect("w", "local w")
expect("gx", "local gx")
app:lua([[
  local ui, map = naive.ui, naive.keymap
  local setup = naive.buffers.after_setup
  local stop = setup(function() end)
  local root = ui.root()
  ui.root(function(ctx)
    local function blocked(fn, ...)
      local ok, err = pcall(fn, ...)
      assert(not ok and tostring(err):find("during render"), tostring(err))
    end
    blocked(setup, function() end)
    blocked(stop)
    blocked(map.del, "n", "gx", {buffer = words})
    checked_render = true
    return root(ctx)
  end)
  function restore_root()
    assert(checked_render)
    ui.root(root)
    stop()
  end
]])
app:lua("restore_root()")
expect("gx", "local gx")
expect("gg0ywX", "one:0")
app:lua([[assert(naive.registers.get().text == "one ")]])

app:lua([[
  local map = naive.keymap.set
  map("n", "ys", function() hit = "ys" end)
  local opts = {buffer=words}
  map({"x","o"}, "it", function(ctx)
    local a,b = ctx.document:item_bounds(ctx.cursor.item,ctx.count)
    return ctx:range(a,b,"line","inclusive")
  end,opts)
  map({"n","x","o"}, "]d", function(ctx)
    local p = ctx.document:next_item(ctx.cursor,ctx.count)
    if not p then return ctx:no_target() end
    assert(ctx.document:slice(ctx.cursor,p)=="one two\n")
    return ctx:motion(p,"character","exclusive")
  end,opts)
  map("n","Y","yit",{buffer=words,remap=true})
  map("n","B","yit",opts)
  map("n","gQ",function(ctx)
    return ctx:operator(function(value) hit=value.register .. ":" .. value.text end,{default="it"})
  end,opts)
  map("n","Q",function(ctx)
    return ctx:operator(function(value) hit=value.text end)
  end,opts)
  function copied(text, name)
    local got=naive.registers.get(name).text
    assert(got==text,got .. " ~= " .. text)
  end
]])
expect("ys", "ys")
expect("Q<Esc>X", "one:0")
expect("Q<C-c>X", "one:0")
expect("VVX", "one:0")
app:lua([[naive.keymap.del("n", "j")]])
expect("jX", "one:0")
expect("<Down>X", "two:0")
expect("<Up>X", "one:0")
app:lua([[naive.keymap.set("n", "j", naive.motions.down, {default=true})]])
app:feed("yit")
app:lua([[copied("one two")]])
app:feed("yiwB")
app:lua([[copied("one")]])
app:feed("Y")
app:lua([[copied("one two")]])
app:feed("y]d")
app:lua([[copied("one two\n")]])
expect('"agQgQ', "a:one two")
expect("2QQ", "one two\nthree four")
expect("Qiw", "one")
expect("]dX", "two:0")
app:feed("vity")
app:lua([[copied("three four")]])
app:lua([[
  local map = naive.keymap.set
  map("n","H",function() hit="default" end,{default=true})
  map("n","H",function() hit="global" end)
  bind("n","H","local")
  map("n","<leader>d","diw",{buffer=words})
  map("n","a","b",{remap=true})
  map("n","b","a",{remap=true})
]])
expect("H", "local")
app:lua([[naive.keymap.del("n","H",{buffer=words})]])
expect("H", "global")
app:lua([[naive.keymap.del("n","H",{default=true})]])
expect("H", "global")
app:lua([[naive.keymap.set("n","H",function() hit="default" end,{default=true})]])
expect("H", "global")
app:lua([[naive.keymap.del("n","H")]])
app:lua([[hit = "none"]])
app:feed("H")
app:lua([[assert(hit == "none", tostring(hit))]])
expect(",dX", "two:0")
app:lua([[copied("three four")]])
expect("aX", "two:0")

local draft = naive.headless.new { width = 90, height = 25 }
draft:open("/work/draft")
draft:lua([[
  local map = naive.keymap.set
  map({"n","x"},"j",function(ctx)
    given = ctx.count_given
    return given and "j" or "gj"
  end,{expr=true})
  map("n","X","dw")
  map("n","w","w")
  map("n","J","gj")
  map("n","a","$")
  map("n","Q",function(ctx)
    return ctx:operator(function(value) hit=value.text; snapshot=value end)
  end)
  function check(text) assert(naive.sessions.draft(1)==text, naive.sessions.draft(1)) end
]])
draft:feed("ired green blue<C-n>next<C-n>end<Esc>gg0X.")
draft:lua([[check("blue\nnext\nend")]])
draft:feed("uu0dj")
draft:lua([[check("end")]])
draft:feed("ugg0j")
draft:lua([[assert(given==false)]])
draft:feed("1j")
draft:lua([[assert(given==true)]])
draft:feed('gg0"ayiwQQ')
draft:lua([[assert(hit=="red green blue" and naive.registers.get("a").text=="red")]])
draft:lua([[assert(snapshot.range.start==0 and snapshot.range["end"]==14 and snapshot.source==hit)]])
draft:feed('0"b2Q2w')
draft:lua([[assert(snapshot.count==4 and snapshot.count_given and snapshot.register=="b")]])
draft:feed("gg0ra")
draft:lua([[check("aed green blue\nnext\nend")]])

app:lua([[
  local map = naive.keymap.set
  local calls = 0
  local stop = naive.buffers.after_setup(function(b)
    if b.key == "source" then
      assert(b == words and b.resource == words.resource)
      calls = calls+1
      map("n","M","vity",{buffer=b,remap=true})
    end
  end)
  assert(calls==1)
  stop()
  local owner=naive.resources.create{render=function() error("not mounted") end}
  naive.buffers.after_setup(function(b)
    if b.key=="pending" then
      assert(b.revision==1)
      installed=true
    end
  end)
  naive.buffers.get_or_create(owner,"pending"):replace({})
  assert(not installed)
]])
app:feed("ggM")
app:lua([[assert(installed); copied("one two")]])
app:lua([[
  naive.keymap.set("n","Z","y",{buffer=words})
  naive.keymap.set("n","W",function() hit="unsafe" end,{buffer=words})
  naive.keymap.set("o","iW","iw",{buffer=words})
]])
app:feed("Z")
app:lua([[hit=nil; words:replace({{id="new",lines={{id="a",text="new text"}}}})]])
app:feed("iW")
app:lua([[assert(not hit); copied("one two")]])
app:feed("Zi<Esc>W")
app:lua([[assert(hit=="unsafe")]])
draft:lua([[
  naive.keymap.set("n","X",function() error("must not run on dot") end)
  naive.keymap.set("n","<leader>m","<Cmd>markexample<CR>")
  naive.commands.add("markexample",function() marked=true end)
]])
draft:feed(",m")
draft:lua([[assert(marked)]])

app:lua([[
  naive.keymap.set("n","L",function(ctx)
    local last = ctx.document:advance_bytes(ctx.cursor,3)
    assert(ctx.document:slice(ctx.cursor,last)=="new")
    stale = ctx.reader
    ctx.reader:select(ctx:range(ctx.cursor,last,"character","exclusive"))
  end,{buffer=words})
]])
app:feed("Ly")
app:lua([[copied("new"); assert(not pcall(stale.folded,stale,"new"))]])
draft:feed("0d<C-h><C-l><C-j>w")
draft:lua([[check("aed green blue\nnext\nend")]])
draft:feed("gg0")
draft:lua([[
  naive.keymap.set("n","X","dw")
]])
draft:feed("X")
draft:lua([[
  naive.keymap.set("n","X",function() error("must not run on dot") end)
]])
draft:feed(".")
draft:lua([[check("blue\nnext\nend")]])
draft:feed("uu")
draft:lua([[check("aed green blue\nnext\nend")]])

local wrapped = naive.headless.new { width = 58, height = 19 }
wrapped:open("/work/wrap")
wrapped:lua([[
  naive.keymap.set({"n","x"},"Z",function(ctx)
    byte=ctx.cursor
  end)
]])
wrapped:feed("i" .. ("x"):rep(120) .. "<C-n>short<C-n>last<Esc>gg0jZ")
wrapped:lua([[assert(byte>1 and byte<120); row=byte]])
wrapped:feed("gg02jZ")
wrapped:lua([[assert(byte==2*row-1)]])
wrapped:feed("kZ")
wrapped:lua([[assert(byte==row)]])
wrapped:feed("gg0gjZ")
wrapped:lua([[assert(byte==122)]])
wrapped:feed("gkZ")
wrapped:lua([[assert(byte==1)]])
wrapped:feed("vjZ")
wrapped:lua([[assert(byte==row)]])
wrapped:feed("0gjZ")
wrapped:lua([[assert(byte==122)]])
wrapped:feed("<Esc>gg0yj")
wrapped:lua([[
  local copied = naive.registers.get()
  assert(copied.kind=="line" and copied.text==("x"):rep(120).."\nshort")
]])
wrapped:feed("gg0ygj")
wrapped:lua([[
  local copied = naive.registers.get()
  assert(copied.kind=="character" and copied.text==("x"):rep(row-1))
]])
wrapped:feed("gg0dj")
wrapped:lua([[assert(naive.sessions.draft(1)=="last")]])
wrapped:feed("ugg0cjnew<Esc>")
wrapped:lua([[assert(naive.sessions.draft(1)=="new\nlast")]])
wrapped:feed("ugg0dgj")
wrapped:lua([[assert(naive.sessions.draft(1)==("x"):rep(121-row).."\nshort\nlast")]])
wrapped:feed("ugg0vjjd")
wrapped:lua([[rest=#naive.sessions.draft(1); cut=120+11-rest; assert(cut==2*row-1)]])
wrapped:feed("u")
wrapped:lua([[
  naive.keymap.set({"n","x"},"j","gj")
  naive.keymap.set({"n","x"},"k",naive.motions.up)
]])
wrapped:feed("gg0jZ")
wrapped:lua([[assert(byte==122)]])
wrapped:feed("kZ")
wrapped:lua([[assert(byte==1)]])
wrapped:feed("vjZ<Esc>")
wrapped:lua([[assert(byte==122)]])
wrapped:lua([[
  naive.keymap.set({"n","x"},"j",function(ctx)
    return ctx.count_given and "gj" or "j"
  end,{expr=true})
]])
wrapped:feed("gg0jZ")
wrapped:lua([[assert(byte==row)]])
wrapped:feed("gg01jZ")
wrapped:lua([[assert(byte==122)]])

local edit = naive.headless.new { width = 90, height = 22 }
edit:open("/work/change")
edit:lua([[
  local map = naive.keymap.set
  naive.keymap.del("n", "w")
  map("n", "z<Tab>", function() tab_hit = true end)
  map("n", "Z", "ciwNEW<Esc>")
  map("n", "X", "ciwhello<Esc>")
  map("n", "F", "afoo<Esc>")
  map("n", "B", "A!<Esc>")
  map("n", "H", "iabc<Esc>", { remap = true })
  map("n", "a", function() error("insert literal reached a shortcut") end)
  map("n", "K", function()
    calls = (calls or 0) + 1
    return "ciwX<Esc>w"
  end, { expr = true })
  map("n", "L", "A<CR>café<Esc>")
  map("n", "M", "w.e")
  map("n", "N", "i未")
  map("n", "P", "i!<Esc>Qix<Esc>", { remap = true })
  map("n", "Q", function() naive.windows.split("right") end)
]])
local function changed(keys, expected, mode)
  edit:feed(keys)
  assert(edit:inspect().mode == (mode or "Normal"), edit:screen())
  edit:lua(("assert(naive.sessions.draft(1) == %q, naive.sessions.draft(1))"):format(expected))
end
local original = "one two three"
changed("ione two three<Esc>gg0Z", "NEW two three")
changed("w.", "NEW NEW three")
changed("uu", original)
changed("z<Tab>", original)
edit:lua("assert(tab_hit)")
changed("gg0X", "hello two three")
changed("F", "hellofoo two three")
changed("i!<Esc>u", "hellofoo two three")
changed("uu", original)
changed("0B", original .. "!")
changed(".", original .. "!!")
changed("uu0H", "abc" .. original)
changed("u0K", "X two three")
changed(".", "X X three")
edit:lua("assert(calls == 1)")
changed("uu0L", original .. "\ncafé")
changed("u0Z0M", "NEW NEW three")
changed("uu0N", "未" .. original, "Insert")
changed("完<Esc>u", original)
changed("0P", "!" .. original)
changed("<C-h>", "!" .. original)

app:lua([[
  local map = naive.keymap.set
  map("n", "Z", "ciwNEW<Esc>", { buffer = words, remap = true })
  map("n", "N", function() hit = "leaked" end, { buffer = words })
  map("n", "M", "w.e", { buffer = words })
  for _, key in ipairs { "<C-g>", "<S-Tab>" } do
    assert(not pcall(map, "n", key, "dw", { buffer = words }))
  end
  assert(not pcall(map, "n", "Z", "<Cmd>broken", { buffer = words }))
  map("n", "<CR>", "w", { buffer = words })
  map("n", "<Tab>", "0", { buffer = words })
]])
expect("gg0ZX", "new:0")
expect("<CR>X", "new:4")
expect("<Tab>X", "new:0")
app:lua([[copied("new")]])

local list = naive.headless.new()
list:open("/work/list")
list:feed("<Esc>")
list:lua([[
  naive.keymap.set("n", "j", function(ctx)
    called = true
    return ctx.count_given and "j" or "gj"
  end, { expr = true })
  naive.windows.open(naive.resources.create {
    render = function(win)
      local view=require("naive.ui.rows").view(win.resource,"letters",{j={"gj"}})
      local function row(id) return {id=id,text={naive.ui.span(id)},on_activate=function() activated=id end} end
      return view:document({row("a"),row("b")},{key="letters"})
    end,
  }, { split = "right" })
]])
list:feed("j<CR>")
list:lua([[assert(activated == "b" and not called, tostring(activated))]])

list:lua([[naive.keymap.set("x","J",function() stale=true end)]])
list:feed("vJ<Esc>")
list:lua([[
  assert(stale)
  stale=false
  naive.keymap.set("x","J","l")
]])
list:feed("vJ<Esc>")
list:lua("assert(not stale)")

local safe = naive.headless.new { width = 110, height = 25 }
safe:open("/work/chat")
safe:submit("Check build")
safe:notify("approval", { session = 1, text = "Run tests?" })
safe:feed("<Esc>iabc<Esc>gg0yiw")
safe:wait(20)
local clipboard = safe:inspect().clipboard
assert(clipboard == "abc")
safe:lua([[
  local map = naive.keymap.set
  naive.keymap.del("n", "w")
  map("n", "Q", function() landed = true end)
  function pending()
    local request = naive.requests.list()[1]
    assert(request and request.id == "approval-1", "approval is no longer pending")
    assert(naive.sessions.draft(1) == "abc")
    assert(naive.registers.get().text == "abc")
    assert(#naive.sessions.turns(1)==1 and naive.sessions.turns(1)[1].status=="working")
  end
  map("n", "H", function(ctx) return ctx:motion(ctx.cursor, "character", "exclusive") end)
  map("n", "T", function(ctx) return ctx:no_target() end)
  map("n", "J", function() return "fzn" end, {expr=true})
  pending()
]])
local function failed(rhs)
  safe:lua(('naive.keymap.set("n","Z",%q,{remap=true})'):format(rhs))
  local panel = safe:inspect().focused
  safe:feed("Z")
  assert(safe:inspect().focused == panel, rhs)
  safe:lua("pending()")
  safe:wait(20)
  assert(safe:inspect().clipboard == clipboard, rhs)
end
local function check_edges(adjacent)
  for _, rhs in ipairs {
    "hn",
    "bn",
    "Bn",
    "$ln",
    "G$wn",
    "G$en",
    "G$Wn",
    "G$En",
    "hx",
    "bx",
    "$lx",
    "hyl",
    "byl",
    "$lyh",
    "G$wyh",
    "G$eyh",
    "vhy",
    "$vly",
    "vby",
    "$vEy",
    "vh<Esc>n",
    "$vl<Esc>n",
  } do
    safe:feed("gg0")
    failed(rhs)
    if rhs:find("v") then
      safe:feed("<Esc>")
    end
  end
  for _, motion in ipairs { "gg0", "0", "^", "$$", "t" .. adjacent, "l", "lh", "9l", "e", "w", "$b" } do
    safe:feed("gg0")
    safe:lua(('landed = false; naive.keymap.set("n", "Z", %q, { remap = true })'):format(motion .. "Q"))
    safe:feed("Z")
    safe:lua(("assert(landed, %q); pending()"):format(motion))
  end
  safe:feed("gg0")
end
check_edges("b")
for _, rhs in ipairs {
  "fzn",
  "di(n",
  "ci(new",
  "fzx",
  "di(x",
  "fzi!<CR>",
  "fzgay",
  "fzgax",
  "vfz<Esc>n",
  "Hn",
  "Tn",
  "J",
  "i<Esc>fzn",
} do
  failed(rhs)
  if rhs:sub(1, 1) == "v" then
    safe:feed("<Esc>")
  end
end
safe:feed("fzl")
safe:lua([[
  naive.keymap.set("n", "X", function(ctx) byte=ctx.cursor end)
]])
safe:feed("X")
safe:lua([[
  assert(byte==2)
  local owner = naive.resources.create {
    render = function(win) return naive.ui.document { key = "safe", buffer = win.primary } end,
  }
  doc = naive.buffers.get_or_create(owner, "words")
  doc:replace { {id="row", lines={{id="a", text="one two"}}} }
  naive.windows.open(doc, { split = "right" })
]])
check_edges("n")
for _, rhs in ipairs { "fzn", "fzyw", "fzgay", "fzgax", "Hn", "Tn", "J", "vfz<Esc>n" } do
  failed(rhs)
  if rhs:sub(1, 1) == "v" then
    safe:feed("<Esc>")
  end
end
safe:lua([[naive.keymap.set("n","Z","feyiw")]])
safe:feed("Z")
safe:lua([[assert(naive.registers.get().text == "one")]])
safe:feed("gg0hyl")
safe:lua([[assert(naive.registers.get().text == "o")]])
safe:lua([[naive.keymap.set("n", "Z", "gg0vly")]])
safe:feed("Z")
safe:lua([[assert(naive.registers.get().text == "on")]])

local repeat_edit = naive.headless.new()
repeat_edit:open("/work/dot")
repeat_edit:lua([[
  local map = naive.keymap.set
  naive.keymap.del("n", "w")
  map("n", "Z", "jdw")
  map("n", "X", "wciw")
  map({"x","o"}, "aw", function(ctx)
    local _, last = ctx.text:find("%w+%s*", ctx.cursor)
    return ctx:range(ctx.cursor, last, "character", "inclusive")
  end)
  map({"x","o"}, "]w", function(ctx)
    local _, last = ctx.text:find("%w+%s*", ctx.cursor)
    return ctx:motion(last, "character", "inclusive")
  end)
  function check(expected)
    local text=naive.sessions.draft(1)
    assert(text == expected, text)
  end
]])
repeat_edit:feed("ione two three<C-n>red green blue<C-n>last<Esc>gg0Z.")
repeat_edit:lua([[check("one two three\nblue\nlast")]])
repeat_edit:feed("uugg0XHi<Esc>0.")
repeat_edit:lua([[check("Hi Hi three\nred green blue\nlast")]])
for _, target in ipairs { "aw", "]w" } do
  repeat_edit:feed("uugg0v" .. target .. "d.")
  repeat_edit:lua([[check("three\nred green blue\nlast")]])
end
repeat_edit:lua([[naive.keymap.set("x","]w",function() error("stale mapping") end)]])
repeat_edit:feed(".")
repeat_edit:lua([[check("three\nred green blue\nlast")]])

local delayed = naive.headless.new()
delayed:open("/work/delayed")
delayed:lua([[
  local map = naive.keymap.set
  map("n","M",function(ctx)
    naive.sleep(50)
    motion_done=true
    return ctx:motion(6,"character","exclusive")
  end)
  map("n","Q",function(ctx)
    naive.sleep(50)
    op_done=true
    return ctx:operator(function() error("expired operator") end)
  end)
  map("n","Z","Mx",{remap=true})
  map("n","B","<Esc>x")
  map("n","R","<C-r>")
]])
delayed:feed("ione two three<Esc>gg0Zd")
delayed:wait(100)
delayed:feed("w")
delayed:lua([[assert(motion_done and naive.sessions.draft(1)=="two three")]])
delayed:feed("u0Qd")
delayed:wait(100)
delayed:feed("w")
delayed:lua([[assert(op_done and naive.sessions.draft(1)=="two three")]])
delayed:feed("BuR")
delayed:lua([[assert(naive.sessions.draft(1)=="wo three")]])
app:lua([[
  bind("n","1","digit")
  naive.keymap.set("n",'"',function() hit="quote" end)
]])
expect("1", "digit")
expect('"', "quote")

local chat = naive.headless.new { width = 85, height = 16 }
chat:open("/work/legacy")
chat:submit("Scroll this message")
chat:notify("reply", { session = 1, text = ("line\n"):rep(60) .. "bottom" })
chat:lua([[
  naive.keymap.set("n","k",function(ctx)
    called=true
    return ctx.count_given and "k" or "gk"
  end,{expr=true})
]])
chat:feed("<Esc><C-k>")
assert(chat:screen():find("bottom"), chat:screen())
chat:feed("k20k")
assert(not chat:screen():find("bottom"), chat:screen())
chat:lua([[assert(called)]])

local edge = naive.headless.new()
edge:open("/work/edge")
edge:feed("iabc<Esc>")
for _, rhs in ipairs { "gg0x", "0x", "^x", "tbx" } do
  edge:lua(('naive.keymap.set("n", "Z", %q)'):format(rhs))
  edge:feed("gg0Z")
  edge:lua([[assert(naive.sessions.draft(1) == "bc")]])
  edge:feed("u")
end
for _, rhs in ipairs { "$x", "dl", "dw", "de" } do
  edge:lua(('naive.keymap.set("n", "Z", %q)'):format(rhs))
  edge:feed("$Z")
  edge:lua([[assert(naive.sessions.draft(1) == "ab")]])
  edge:feed("u")
end
edge:feed("gg0hx")
edge:lua([[assert(naive.sessions.draft(1) == "bc")]])

local scoped = naive.headless.new()
scoped:open("/work/scoped")
scoped:lua([[
  local map = naive.keymap.set
  map("x","j",function(ctx) hit = ctx.text:sub(ctx.cursor, ctx.cursor) end)
  map("x","X","l")
  map("x","X",function(ctx) hit = ctx.text:sub(ctx.cursor, ctx.cursor) end)
  map("o","k",function(ctx) return ctx:range(ctx.cursor, ctx.cursor, "character", "inclusive") end)
]])
scoped:feed("iabc<C-n>def<Esc>gg0vj")
scoped:lua([[assert(hit=="a",tostring(hit)); hit=nil]])
scoped:feed("<Esc>0vX")
scoped:lua([[assert(hit=="a",tostring(hit))]])
scoped:feed("<Esc>0yk")
scoped:lua([[assert(naive.registers.get().text=="a")]])
scoped:lua([[
  local map = naive.keymap.set
  map("x","M",function(ctx) hit = ctx.text:sub(ctx.cursor, ctx.cursor) end)
  map("n","Z","vM<Esc>",{remap=true})
  map("x","l",function() error("nonrecursive expansion") end)
  naive.keymap.del("x","X")
  hit=nil
]])
scoped:feed("gg0Z")
scoped:lua([[assert(hit=="a"); assert(naive.sessions.draft(1)=="abc\ndef")]])
scoped:lua([[
  naive.keymap.set("x","X","l")
  naive.keymap.set("x","j","l")
  hit=nil
]])
scoped:feed("<Esc>gg0vXy")
scoped:lua([[assert(naive.registers.get().text=="ab")]])
scoped:feed("gg0vjy")
scoped:lua([[assert(not hit and naive.registers.get().text=="ab")]])

local reader = naive.headless.new { width = 65, height = 12 }
reader:open("/work/reader")
reader:feed("<Esc>")
reader:lua([[
  local ui = naive.ui
  local resource = naive.resources.create { render = function() error("root") end }
  doc = naive.buffers.get_or_create(resource, "test")
  doc:replace {
    { id = "one", lines = {{id="a", text="one two three"}} },
    { id = "two", lines = {{id="a", text="apple pie"}, {id="b", text="detail"}} },
    { id = "three", lines = {{id="a", text="final"}} },
  }
  ui.root(function() return ui.document {key="body",buffer=doc} end)
  opts = {buffer=doc}
  map = naive.keymap.set
  map("n","X",function(ctx) pos=ctx.cursor.item .. ":" .. ctx.cursor.line .. ":" .. ctx.cursor.byte end,opts)
]])
local function at(keys, expected)
  reader:lua("pos=nil")
  reader:feed(keys .. "X")
  reader:lua(("assert(pos==%q,tostring(pos))"):format(expected))
end

reader:lua([[
  map("n","Q",function(ctx)
    return ctx:operator(function(v)
      seen=v.text
    end)
  end,opts)
]])
at("gg0yiw$QFt", "one:a:8")
reader:lua([[
  assert(seen=="thre",tostring(seen))
  assert(naive.registers.get().text=="one")
]])
at(";", "one:a:4")

reader:lua([[
  naive.commands.add("pressed",function() pressed = true end)
  map("n","<CR>",function() called=true end,opts)
]])
reader:click(2, 1)
at("", "two:a:0")
reader:lua([[assert(not called); map("n","<CR>","l",opts)]])
reader:click(2, 0)
at("", "one:a:0")
at("<CR>", "one:a:1")
reader:lua([[map("n","<CR>","<Cmd>pressed<CR>",opts)]])
reader:click(2, 1)
at("", "two:a:0")
reader:lua("assert(not pressed)")
reader:feed("<CR>")
reader:lua("assert(pressed)")

reader:lua([[
  map("n","S",function(ctx)
    ctx.reader:move(ctx.document:next_item(ctx.cursor,1))
    ctx.reader:fold("two",true)
    naive.sleep(60)
    resumed=true
  end,opts)
]])
at("gg0S", "one:a:0")
reader:wait(100)
reader:lua("assert(resumed)")
at("jj", "two:b:0")

reader:lua([[
  map("n","Z",function(ctx)
    local p = ctx.document:next_item(ctx.cursor,1)
    ctx.reader:move(p)
    ctx.reader:reveal(p)
    ctx.reader:fold(p.item,true)
    assert(ctx.reader:folded(p.item))
    ctx.reader:fold(ctx.cursor.item,true)
    completed = true
  end,opts)
]])
at("gg0Z", "two:a:0")
reader:lua("assert(completed)")
at("j", "three:a:0")

reader:lua([[
  map("n","H",function(ctx)
    ctx.reader:fold("two",false)
    assert(not ctx.reader:folded("two"))
    ctx.reader:select(ctx:range(ctx.cursor,ctx.document:advance_bytes(ctx.cursor,7),"character","exclusive"))
    ctx.reader:reveal(ctx.cursor)
  end,opts)
]])
reader:feed("gg0Hy")
reader:lua([[assert(naive.registers.get().text=="one two")]])
at("jj", "two:b:0")

reader:lua([[
  local photo = { id = "photo", lines = { { id = "view", media = {
    width_px = 2, height_px = 1, max_rows = 6, alt = "ALT",
  } } } }
  function before_photo(text)
    doc:replace { { id = "before", lines = { { id = "body", text = text } } }, photo }
  end
  map("o", "]d", function(ctx)
    return ctx:motion(ctx.document:next_item(ctx.cursor, 1), "character", "exclusive")
  end, opts)
  map("o", "ir", function(ctx)
    return ctx:range(ctx.cursor, ctx.document:next_item(ctx.cursor, 1), "character", "exclusive")
  end, opts)
  map("o", "ib", function(ctx)
    local first, last = ctx.document:item_bounds(ctx.cursor.item)
    return ctx:range(first, last, "character", "inclusive")
  end, opts)
  before_photo("")
]])
local function yank_before_photo(keys)
  reader:feed("Gyygg" .. keys)
  reader:wait(20)
  return reader:inspect().clipboard
end
local blank = yank_before_photo("vy")
reader:lua('before_photo("abcdef")')
local motion = yank_before_photo("y]d")
local exclusive = yank_before_photo("yir")
local inclusive = yank_before_photo("yib")
assert(blank == "\n" and motion == "abcdef\n" and exclusive == "abcdef\n" and inclusive == "abcdef\n",
  ("vy=%q y]d=%q yir=%q yib=%q"):format(blank, motion, exclusive, inclusive))
reader:feed("jvy")
reader:wait(20)
assert(reader:inspect().clipboard == "ALT")
assert(yank_before_photo("vjy") == "abcdef\nALT")

local field = naive.headless.new { width = 60, height = 20 }
field:open("/work/field")
field:feed("<Esc>")
field:lua([[
  naive.ui.float {
    mode = "insert", multiline = true,
    keys = { n = {}, i = {} },
    on_change = function(text) typed = text end,
    render = function() return { width = 20, height = 8, view = naive.ui.field {} } end,
  }
]])
field:feed(("x"):rep(30) .. "<C-n>short<C-n>last<Esc>gg0jx")
field:lua([[assert(typed == ("x"):rep(29) .. "\nshort\nlast", typed)]])
field:feed("ugg0gjx")
field:lua([[assert(typed == ("x"):rep(30) .. "\nhort\nlast", typed)]])
field:feed("ugg0dj")
field:lua([[assert(typed == "last", typed)]])
