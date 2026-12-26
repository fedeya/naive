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
expect("gg0ywX", "one:0")
app:lua([[assert(require("naive.objects").get().text == "one ")]])
