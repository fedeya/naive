-- Run with --config examples/inbox.lua. The plugin only uses public APIs.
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
    local selection = naive.ui.selection()
    local at = selection.all[selection.cursor]
    assert(at.item == item and at.line == line, at.item .. "/" .. at.line)
    assert((selection.anchor and selection.all[selection.anchor].line) == anchor)
  end
  check(first, "d7", "title")
]])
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

-- The same document in two slots and in the root. Reorder the slots,
-- change one projection and check that the other readers are unaffected.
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
slots:lua([[assert(naive.ui.selection().items[1].item == "i100"); switch = false]])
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
