local function reply(markdown)
  local app = naive.headless.new({ width = 130, height = 80, cwd = "." })
  app:open("screens")
  app:submit("Review the screenshots")
  app:notify("reply", { session = 1, text = markdown })
  return app
end

local reader = naive.headless.new({ width = 100, height = 24, cwd = ".", cell = { 9, 18 } })
reader:open("screens")
reader:lua([[
  visible = {}
  naive.image.on_visible = function(rows) visible = rows end
  naive.transcript.bodies.message = function()
    local entries = {}
    for index = 1, 129 do
      local image = {
        graphic = tostring(index), width = 1500, height = 4,
        columns = 1, rows = 1, rgba = "AAAA/w==",
      }
      entries[index] = { offset = index, thumbnail = image }
    end
    return { format = "markdown", images = entries, columns = 88, rows = 22 }
  end
]])
reader:submit("Inspect")
reader:notify("reply", { session = 1, text = ("a"):rep(129) .. " ![Before](one%20shot.png)" })
reader:lua('assert(visible["129"] and visible["129"].missing and visible["1"] == nil)')
reader:feed("<Esc>gg")
reader:lua('assert(visible["1"] and visible["1"].missing and visible["129"] == nil)')
reader:feed("G")
reader:lua('assert(visible["129"] and visible["129"].missing and visible["1"] == nil)')
reader:lua([[
  assert(visible["116"] and visible["116"].missing)
  uncover = naive.ui.float { focusable = false, width = 100, height = 10, y = 0, view = naive.ui.text("Panel") }
]])
reader:lua('assert(visible["129"] and visible["129"].missing and visible["116"] == nil)')
reader:lua("uncover()")
reader:lua('assert(visible["116"] and visible["116"].missing)')
reader:feed("i/")
reader:lua('assert(visible["116"] and visible["116"].missing and visible["129"] == nil)')
reader:feed("<BS>")
reader:lua('assert(visible["116"] and visible["116"].missing and visible["129"] and visible["129"].missing)')

local app = reply("![Before](one%20shot.png) v1\n\n[After](two.PNG)\n\nDone")
local screen = app:screen()
local first = assert(screen:find("Before"))
local top = assert(screen:find("▀", first))
local second = assert(screen:find("After", top), screen)
local bottom = assert(screen:find("▀", second), screen)
assert(screen:find("Done", bottom))
app:lua([[
  naive.system = function(argv)
    if argv[1] == "uname" then return { code = 0, stdout = "Darwin" } end
    if argv[1] == "sh" then return { code = 0, stdout = "\137PNG\0" } end
    opened = argv[2]
    return { code = 0 }
  end
]])
local function click(glyph)
  for x, y, symbol in app:cells() do
    if symbol == glyph then app:click(x, y) return end
  end
  error("Missing " .. glyph)
end
click("B")
assert(app:lua("=opened") == '"./screens/one shot.png"', app:lua("=opened"))
app:lua("opened = nil")
click("▀")
assert(app:screen():find("Esc close") and app:lua("=opened") == "nil", app:screen())
local function assert_centered(width, height)
  local left, right, top, bottom = width, 0, height, 0
  for x, y, symbol in app:cells() do
    if symbol == "▀" then
      left, right = math.min(left, x), math.max(right, x)
      top, bottom = math.min(top, y), math.max(bottom, y)
    end
  end
  assert(left <= right and top <= bottom)
  assert(math.abs(left - (width - 1 - right)) <= 1)
  assert(math.abs(top - (height - 1 - bottom)) <= 1)
end
assert_centered(130, 80)
click("▀")
assert(app:screen():find("Esc close"))
app:feed("+")
assert(not app:screen():find("%%") and not app:screen():find("zoom"), app:screen())
app:feed("<Esc>")
assert(app:screen() == screen)
app:resize(50, 24)
assert(app:screen():find("▀"))

local external = reply("[External](../outside.png)")
assert(external:screen():find("▀"), external:screen())
external:feed(":images<CR>")
assert(external:screen():find("Esc close"), external:screen())

local skipped = reply([[
`![example](two.PNG)`

```md
[Example](one%20shot.png)
```

![Remote](https://example.invalid/image.png)
[Missing](missing.png)
]])
assert(not skipped:screen():find("▀"))


app:resize(110, 40)
app:submit("Next")
app:notify("image", {
  session = 1, name = "marker.png",
  base64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAIAAAAW4yFwAAAADUlEQVR4nGP4zwAC/wEIAAH/2ZC7NQAAAABJRU5ErkJggg==",
})
app:notify("reply", {session = 1, text = "Ready"})
app:feed(":images<CR>")
assert(app:screen():find("Image 2/2") and app:screen():find("1×2"), app:screen())
assert_centered(110, 40)
app:feed("<Left>")
assert(app:screen():find("Image 1/2") and not app:screen():find("1×2"), app:screen())
app:feed("l")
assert(app:screen():find("Image 2/2"), app:screen())
app:feed("<Esc>")
assert(app:screen():find("Ready"))

local zoom = naive.headless.new({ width = 82, height = 32, cell = { 8, 16 } })
zoom:open("/work/example")
for _, name in ipairs({ "first", "second" }) do
  zoom:submit("Review")
  zoom:notify("image", {
    session = 1, name = name .. ".png",
    base64 = name == "first"
      and "iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAIAAAAW4yFwAAAADUlEQVR4nGP4zwAC/wEIAAH/2ZC7NQAAAABJRU5ErkJggg=="
      or "R0lGODlhAQABAIAAAP8AAAAAACwAAAAAAQABAAACAkQBADs=",
  })
  zoom:notify("reply", { session = 1, text = "Done" })
end
zoom:lua([[
  local ui = require("naive.ui")
  local image = ui.image
  ui.image = function(node)
    last_scale = node.zoom or "fit"
    return image(node)
  end
]])
zoom:feed(":images<CR>")
assert(zoom:lua("=last_scale") == '"fit"')
local function status(text)
  assert(zoom:screen():find(text, 1, true), zoom:screen())
end
status("1×1 · 48000%")
local function paint(expected, reset)
  zoom:begin_frame(reset)
  local _, bytes, _, _, visible = zoom:end_frame()
  assert(visible == expected, zoom:screen())
  return bytes
end
local function reveal(reset)
  zoom:lua([[
    remove = naive.ui.float { focusable = false, width = 32, height = 4, view = naive.ui.text("Panel") }
  ]])
  paint(0, reset)
  zoom:scroll(40, 15, "down")
  status("1×1 · 48000%")
  zoom:lua("remove()")
  return paint(1)
end
paint(1, true)
local warm = reveal()
local cold = reveal(true)
assert(warm < cold, ("Expected upload reuse, got %d warm and %d cold bytes"):format(warm, cold))
zoom:feed("+")
status("1×1 · 52800%")
zoom:feed("-")
status("1×1 · 48000%")
zoom:scroll(40, 15, "down")
status("1×1 · 43636%")
zoom:feed("1")
status("1×1 · 100%")
assert(zoom:lua("=last_scale") == "1")
zoom:feed("+")
status("1×1 · 150%")
zoom:feed("2")
status("1×1 · 200%")
zoom:feed("=")
status("1×1 · 300%")
zoom:feed("h")
status("Image 1/2")
assert(zoom:lua("=last_scale") == '"fit"')
status("1×2 · 24000%")
zoom:scroll(40, 15, "up")
status("1×2 · 26400%")
status("drag hjkl move")
zoom:feed("0")
assert(zoom:lua("=last_scale") == '"fit"')
zoom:resize(40, 20)
status("1×2 · 14400%")
status("browse   Esc close")
assert(not zoom:screen():find("zoom"), zoom:screen())
zoom:feed("q")
status("Done")

local function viewer(cell, png)
  local app = naive.headless.new({ width = 122, height = 42, cell = cell })
  app:open("/work/example")
  app:submit("Inspect")
  app:notify("image", { session = 1, name = "example.png", base64 = png })
  app:notify("reply", { session = 1, text = "Done" })
  app:feed(":images<CR>")
  return app
end

local function layer(app)
  local _, layers = app:native()
  return assert(layers[1], app:screen())
end

for _, case in ipairs({
  { 16, { 20, 40 }, "iVBORw0KGgoAAAANSUhEUgAAABAAAAAQAQAAAAA3iMLMAAAADElEQVR4nGNgIA0AAAAwAAEWiZrRAAAAAElFTkSuQmCC" },
  { 32, { 10, 24 }, "iVBORw0KGgoAAAANSUhEUgAAACAAAAAgAQAAAABbAUdZAAAADElEQVR4nGNgGNwAAACgAAGwBmIYAAAAAElFTkSuQmCC" },
}) do
  local side, cell, png = table.unpack(case)
  local icon = viewer(cell, png)
  local function square(size)
    local image = layer(icon)
    local x, y, w, h = table.unpack(image.destination)
    assert(w == size and h == size, icon:screen())
    assert(x == (122 * cell[1] - size) // 2 and y == (42 * cell[2] - size) // 2)
    assert(image.source[3] == side and image.source[4] == side)
  end
  local fit = 40 * cell[2]
  square(fit)
  icon:feed("1")
  square(side)
  for i, quarter in ipairs({ 3, 2, 1, 2, 3, 4 }) do
    icon:feed(i <= 3 and "-" or "+")
    square(side * quarter // 4)
  end
  icon:scroll(60, 20, "down")
  square(math.floor(side / 1.1 + 0.5))
  icon:scroll(60, 20, "up")
  square(side)
  icon:scroll(60, 20, "up")
  square(math.floor(side * 1.1 + 0.5))
  icon:feed("2")
  square(side * 2)
  icon:feed("1" .. string.rep("-", 50))
  square(1)
  assert(not icon:screen():find(" · 0%%"))
  icon:feed("0")
  square(fit)
end

for _, cell in ipairs({ { 20, 40 }, { 10, 24 } }) do
  local app = viewer(cell, "iVBORw0KGgoAAAANSUhEUgAAAyAAAAHgAQAAAAB1fDRYAAAARUlEQVR4nO3BAQEAAACCIP+vbkhAAQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAvBr1gAAHGkBofAAAAAElFTkSuQmCC")
  local function full(percent, width, height)
    assert(app:screen():find("800×480 · " .. percent .. "%", 1, true), app:screen())
    local image = layer(app)
    local x, y, w, h = table.unpack(image.source)
    assert(x == 0 and y == 0 and w == 800 and h == 480)
    assert(image.destination[3] == width and image.destination[4] == height)
  end
  local width = 120 * cell[1]
  local percent, height = width * 100 // 800, width * 480 // 800
  full(percent, width, height)
  local before = app:screen()
  app:lua([[
    hide = naive.ui.float { focusable = false, width = 32, height = 4, view = naive.ui.text("Overlay") }
  ]])
  local _, covered = app:native()
  local visible = app:screen()
  assert(#covered == 0 and visible:find("Overlay") and visible:find("▀"), visible)
  app:lua("hide()")
  assert(app:screen() == before)
  full(percent, width, height)
  app:feed("1")
  full(100, 800, 480)
  app:resize(202, 62)
  full(100, 800, 480)
  app:feed("2")
  full(200, 1600, 960)
  app:resize(82, 32)
  assert(app:screen():find("200%%"), app:screen())
  app:resize(122, 42)
  app:feed("0")
  full(percent, width, height)

  app:scroll(90, 20, "up")
  local crop = layer(app).source
  assert(math.abs(crop[1] + 89.5 / 120 * (crop[3] - 800)) <= 1)
  app:drag(90, 20, 20, 20)
  crop = layer(app).source
  assert(crop[1] + crop[3] == 800)
  app:feed("h")
  assert(layer(app).source[1] == 0)
  app:scroll(90, 20, "down")
  full(percent, width, height)
  app:resize(103, 42)
  app:feed("0")
  app:scroll(50, 20, "up")
  app:scroll(50, 20, "down")
  assert(not app:screen():find("drag"), app:screen())

  app:lua([[
    local ui = require("naive.ui")
    local image = ui.image
    ui.image = function(node)
      node.on_click = function(row) clicked = row end
      return image(node)
    end
  ]])
  app:feed("1")
  for _, columns in ipairs({ 103, 62 }) do
    app:resize(columns, 42)
    local x, y = table.unpack(layer(app).destination)
    x, y = x // cell[1], y // cell[2]
    app:lua("clicked = nil")
    app:click(x, y - 1)
    app:lua("assert(clicked == nil)")
    app:click(x, y)
    app:lua("assert(clicked == 1)")
  end
end

local strip = viewer({ 8, 16 }, "iVBORw0KGgoAAAANSUhEUgAAAFAAAA+gAQAAAABFsKbwAAAAQklEQVR4nO3BMQEAAADCoPVPbQ0PoAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAODHAKvgAAGoo1vWAAAAAElFTkSuQmCC")
strip:resize(82, 12)
assert(strip:screen():find("80×4000 · 4%%"), strip:screen())
strip:feed("+")
local preview = layer(strip)
assert(math.abs(preview.source[4] - preview.size[2] / 1.1) <= 1)
for _ = 1, 100 do
  if layer(strip).size[2] == 4000 then break end
  strip:wait(10)
end
assert(layer(strip).source[4] == 3636)
strip:feed("-")
assert(layer(strip).source[4] == 4000)
strip:feed("1j")
assert(layer(strip).source[2] == 1940)
strip:feed("0")
assert(layer(strip).source[2] == 0)
assert(not strip:screen():find("Reduced"))

strip:feed("q")
strip:lua("naive.image.original = function() return nil end")
strip:feed(":images<CR>")
for _ = 1, 100 do
  if strip:screen():find("Reduced") then break end
  strip:wait(10)
end
strip:feed("1")
local pixels = layer(strip).size
assert(pixels[2] < 4000)
assert(strip:screen():find(("Reduced to %d×%d"):format(pixels[1], pixels[2]), 1, true), strip:screen())
assert(strip:screen():find("80×4000 · 100%%"), strip:screen())

local projected = naive.headless.new({ width = 39, height = 10, cell = { 10, 24 } })
projected:open("/work/example")
projected:lua([[
  local gif = "GIF89a\1\0\1\0\128\0\0\0\0\0\255\255\255,\0\0\0\0\1\0\1\0\0\2\2D\1\0;"
  naive.defer(0, function()
    local image = assert(naive.image.decode(gif))
    local lines = naive.ui.image_rows(image, 39, 10, { width = 10, height = 24 })
    naive.ui.root(function()
      return naive.ui.row{naive.ui.text(lines),naive.ui.input{key="focus",width=1,on_submit=function() end}}
    end)
  end)
]])
for _ = 1, 100 do
  projected:wait(10)
  local _, layers = projected:native()
  if layers[1] then break end
end
local placement = layer(projected)
assert(placement.destination[3] == 240 and placement.destination[4] == 240, projected:screen())

local pair = naive.headless.new({ width = 40, height = 8 })
pair:open("/work/example")
pair:lua([[
  local ui = naive.ui
  local pic = { width = 1, height = 2, columns = 1, rows = 2, rgba = "/wAA/wAA//8=" }
  local strip = ui.image_rows(pic, 2, 2)[1]
  local line = { ui.span("|  |  |"), graphics = {
    { column = 1, pixels = strip.pixels }, { column = 4, pixels = strip.pixels },
  } }
  local b=naive.buffers.get_or_create(naive.resources.create{render=function()end},"pair")
  b:replace{{id="both",lines={{id="row",text=""}}}}
  naive.keymap.set("n","<CR>",function(c) clicked=c.column or -1 end,{buffer=b,target="item"})
  ui.root(function()
    return ui.row {
      ui.text({ line }, { width = 10 }),
      ui.document{key="pair",buffer=b,activate_on_click=true,decorate=function() return {suffix=line,graphics=line.graphics} end},
    }
  end)
]])
assert(pair:screen():find("|▀▀|▀▀|   |▀▀|▀▀|", 1, true), pair:screen())
pair:click(14, 0)
assert(pair:lua("=clicked") == "4")
pair:click(11, 0)
assert(pair:lua("=clicked") == "1")
pair:feed("<CR>")
assert(pair:lua("=clicked") == "-1")

for _, width in ipairs({ 120, 50 }) do
  local saved = naive.headless.new({ width = width, height = 46, cwd = ".", backend = "restored_images" })
  saved:open("screens")
  saved:submit("Review exports")
  saved:notify("agent", { session = 1, text = "Design" })
  saved:lua([[
    local decode = naive.image.decode
    naive.image.decode = function(source)
      while not ready do naive.sleep(5) end
      return decode(source)
    end
  ]])
  saved:feed("<Esc>gasDesign<CR>")
  local function wait_for_pixel(previous)
    for _ = 1, 100 do
      saved:wait(10)
      for x, y, symbol, fg in saved:cells() do
        if symbol == "▀" then
          if fg and fg ~= previous then return fg, x, y end
          break
        end
      end
    end
    error((previous and "Image did not decode" or "Missing image placeholder") .. "\n" .. saved:screen())
  end
  local fill, x, y = wait_for_pixel()
  local pending = saved:screen()
  assert(pending:find("Both versions") and pending:find("Design"), pending)
  saved:lua("ready = true")
  wait_for_pixel(fill)
  assert(saved:screen() == pending, saved:screen())
  saved:click(x, y)
  assert(saved:screen():find("Esc close"), saved:screen())
end

for _, height in ipairs({ 0, 18, 24 }) do
  local cell = height > 0 and { 9, height } or nil
  local inline = naive.headless.new({ width = 94, height = 24, cell = cell })
  inline:open("/work/example")
  inline:submit("Show the color palette")
  inline:notify("image", {
    session = 1, name = "palette.png",
    base64 = "iVBORw0KGgoAAAANSUhEUgAAAFAAAAAcCAIAAAB56a/tAAAAU0lEQVR4nO3PIRWAMAAFwJVZAUJMz4NemjkkNEJTA40kw0ffe1fgSm1bZDmPyHvPyLOPyNXXSBEWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhb+G/4AOIDTRJex3k8AAAAASUVORK5CYII=",
  })
  local left, top, right, bottom
  for x, y, symbol in inline:cells() do
    if symbol == "▀" then
      left, top = left or x, top or y
      right, bottom = x, y
    end
  end
  local cw, ch = table.unpack(cell or { 9, 18 })
  assert(bottom - top + 1 == (ch == 18 and 8 or 6), inline:screen())
  local _, layers = inline:native()
  local x, y, w, h = table.unpack(layers[1].destination)
  assert(x == left * cw and y == top * ch)
  assert(w == (right - left + 1) * cw and h == (bottom - top + 1) * ch, inline:screen())
  inline:lua(([[
    remove = naive.ui.float {
      focusable = false, x = %d, y = %d, width = 8, height = 2, view = naive.ui.text("Panel"),
    }
  ]]):format(left, top))
  local _, covered = inline:native()
  assert(#covered == 0 and inline:screen():find("Panel"), inline:screen())
  inline:click(left, top)
  inline:lua("remove()")
  assert(not inline:screen():find("Esc close"), inline:screen())
  local _, restored = inline:native()
  assert(#restored == 1)
  inline:click(left, top)
  assert(inline:screen():find("Esc close"), inline:screen())
end

do
  local function write_png(path, bytes)
    local file = assert(io.open(path, "wb"))
    file:write(bytes)
    file:close()
  end
  write_png(
    "screens/cold1.png",
    "\137\80\78\71\13\10\26\10\0\0\0\13\73\72\68\82\0\0\0\1\0\0\0\1\8\2\0\0\0\144\119\83\222\0\0\0\12\73\68\65\84\120\156\99\248\207\192\0\0\3\1\1\0\201\254\146\239\0\0\0\0\73\69\78\68\174\66\96\130"
  )
  write_png(
    "screens/cold2.png",
    "\137\80\78\71\13\10\26\10\0\0\0\13\73\72\68\82\0\0\0\1\0\0\0\1\8\2\0\0\0\144\119\83\222\0\0\0\12\73\68\65\84\120\156\99\96\248\207\0\0\2\2\1\0\123\9\129\120\0\0\0\0\73\69\78\68\174\66\96\130"
  )

  local persisted = naive.headless.new({ width = 100, height = 30, cwd = ".", cell = { 9, 18 } })
  persisted:open("screens")
  persisted:lua([[
    local images = require("naive.images")
    local h1 = "dcf5e1eea025f4e1f2dafcaf87b6a0a2625446a38f6c8da653d6aad69b40b06b"
    assert(not naive.image.cached(h1))
    local saved = { graphic = h1, width = 1, height = 1, columns = 1, rows = 1, rgba = "AAAA/w==" }
    naive.transcript.bodies.message = function(item, view)
      local text = view.text()
      local offset = assert(text:find(")", 1, true))
      local entry = { offset = offset, thumbnail = saved }
      return {
        format = "markdown",
        images = { {
          offset = offset,
          thumbnail = images.resolve(saved, images.entry_source(entry, "./screens", function()
            return images.markdown_links(text)
          end)),
        } },
        columns = 88, rows = 22,
      }
    end
  ]])
  persisted:submit("Reopen persisted image")
  persisted:notify("reply", { session = 1, text = "![Shot](cold1.png)" })
  local repaired = false
  for _ = 1, 60 do
    local _, layers = persisted:native()
    if #layers == 1 then
      repaired = true
      break
    end
    persisted:wait(25)
  end
  assert(repaired, "Persisted image did not recover to a native graphic layer")

  local viewer = naive.headless.new({ width = 100, height = 30, cwd = ".", cell = { 9, 18 } })
  viewer:open("screens")
  viewer:lua([[
    local h2 = "d1826dba838bbec2b20a4aa746f8c7da10e8c25262920b2b2c2771da695a9643"
    assert(not naive.image.cached(h2))
    naive.windows.session = function() return 1 end
    naive.sessions.turns = function()
      return { { items = { {
        kind = "message",
        text = "![Shot](cold2.png)",
        data = { images = { {
          offset = 18, path = "cold2.png",
          thumbnail = { graphic = h2, width = 1, height = 1, columns = 1, rows = 1, rgba = "AAAA/w==" },
        } } },
      } } } }
    end
  ]])
  viewer:feed(":images<CR>")
  local shown = false
  for _ = 1, 60 do
    local _, layers = viewer:native()
    if viewer:screen():find("Esc close", 1, true) and #layers == 1 then
      shown = true
      break
    end
    viewer:wait(25)
  end
  assert(shown, "Fullscreen viewer did not recover unrendered persisted image\n" .. viewer:screen())
  os.remove("screens/cold1.png")
  os.remove("screens/cold2.png")
end

do
  local anim_bytes = "GIF89a\1\0\1\0\128\0\0\255\0\0\0\0\255"
    .. "\33\255\11NETSCAPE2.0\3\1\0\0\0"
    .. "\33\249\4\0\5\0\0\0,\0\0\0\0\1\0\1\0\0\2\2D\1\0"
    .. "\33\249\4\0\5\0\0\0,\0\0\0\0\1\0\1\0\0\2\2L\1\0;"
  local file = assert(io.open("screens/spin.gif", "wb"))
  file:write(anim_bytes)
  file:close()

  local anim = naive.headless.new({ width = 100, height = 30, cwd = ".", cell = { 9, 18 } })
  anim:open("screens")
  anim:submit("Check the animation")
  anim:notify("reply", { session = 1, text = "![Spin](spin.gif)" })

  local seen_pngs = {}
  local distinct = 0
  for _ = 1, 60 do
    local _, layers = anim:native()
    if #layers == 1 and not seen_pngs[layers[1].png] then
      seen_pngs[layers[1].png] = true
      distinct = distinct + 1
      if distinct >= 2 then
        break
      end
    end
    anim:wait(20)
  end
  assert(distinct >= 2, "Inline GIF in transcript did not advance frames")

  anim:feed(":images<CR>")
  local loaded = false
  for _ = 1, 60 do
    local screen = anim:screen()
    if screen:find("Space pause", 1, true) and (screen:find("1/2", 1, true) or screen:find("2/2", 1, true)) then
      loaded = true
      break
    end
    anim:wait(20)
  end
  assert(loaded, "Animated GIF viewer did not load playback controls\n" .. anim:screen())

  anim:feed("<Space>")
  local paused_screen = anim:screen()
  assert(paused_screen:find("paused", 1, true), paused_screen)
  assert(paused_screen:find("Space play", 1, true), paused_screen)
  local _, paused_layers = anim:native()
  assert(#paused_layers == 1)
  local before_png = paused_layers[1].png

  anim:feed(".")
  local stepped_screen = anim:screen()
  assert(stepped_screen:find("paused", 1, true), stepped_screen)
  local _, stepped_layers = anim:native()
  assert(#stepped_layers == 1 and stepped_layers[1].png ~= before_png, "Frame step did not change displayed frame")

  anim:feed(",")
  local _, back_layers = anim:native()
  assert(#back_layers == 1 and back_layers[1].png == before_png, "Backward frame step did not restore previous frame")

  anim:feed("<Space>")
  local resumed = anim:screen()
  assert(not resumed:find("paused", 1, true) and resumed:find("Space pause", 1, true), resumed)

  anim:feed("<Esc>")
  assert(not anim:screen():find("Esc close", 1, true), anim:screen())

  local cold_gif1 = "GIF89a\1\0\1\0\128\0\0\255\0\0\0\255\0"
    .. "\33\255\11NETSCAPE2.0\3\1\0\0\0"
    .. "\33\249\4\0\5\0\0\0,\0\0\0\0\1\0\1\0\0\2\2D\1\0"
    .. "\33\249\4\0\5\0\0\0,\0\0\0\0\1\0\1\0\0\2\2L\1\0;"
  local cold_gif2 = "GIF89a\1\0\1\0\128\0\0\0\255\0\0\0\255"
    .. "\33\255\11NETSCAPE2.0\3\1\0\0\0"
    .. "\33\249\4\0\5\0\0\0,\0\0\0\0\1\0\1\0\0\2\2D\1\0"
    .. "\33\249\4\0\5\0\0\0,\0\0\0\0\1\0\1\0\0\2\2L\1\0;"
  local f1 = assert(io.open("screens/cold_spin1.gif", "wb"))
  f1:write(cold_gif1)
  f1:close()
  local f2 = assert(io.open("screens/cold_spin2.gif", "wb"))
  f2:write(cold_gif2)
  f2:close()

  local cold_inline = naive.headless.new({ width = 100, height = 30, cwd = ".", cell = { 9, 18 } })
  cold_inline:open("screens")
  cold_inline:lua([[
    local images = require("naive.images")
    local h = "3adfcd4bf77726bd7958b0026232323d25c4e9c3cbd9a085b9ad7e3217683c4f"
    assert(not naive.image.cached(h))
    local saved = { graphic = h, width = 1, height = 1, columns = 1, rows = 1, rgba = "AAAA/w==" }
    naive.transcript.bodies.message = function(item, view)
      local text = view.text()
      local offset = assert(text:find(")", 1, true))
      local entry = { offset = offset, path = "screens/cold_spin1.gif", thumbnail = saved }
      return {
        format = "markdown",
        images = { {
          offset = offset,
          thumbnail = images.resolve(saved, images.entry_source(entry, ".", function()
            return images.markdown_links(text)
          end)),
        } },
        columns = 88, rows = 22,
      }
    end
  ]])
  cold_inline:submit("Reopen persisted gif")
  cold_inline:notify("reply", { session = 1, text = "![Spin](cold_spin1.gif)" })
  local cold_seen, cold_distinct = {}, 0
  for _ = 1, 80 do
    local _, layers = cold_inline:native()
    if #layers == 1 and not cold_seen[layers[1].png] then
      cold_seen[layers[1].png] = true
      cold_distinct = cold_distinct + 1
      if cold_distinct >= 2 then
        break
      end
    end
    cold_inline:wait(25)
  end
  assert(cold_distinct >= 2, "Persisted cold GIF without animated flag did not recover and animate inline")

  local cold_viewer = naive.headless.new({ width = 100, height = 30, cwd = ".", cell = { 9, 18 } })
  cold_viewer:open("screens")
  cold_viewer:lua([[
    local h = "7aa5a23c8b98d6535f3f714a13f97f256c4f8627d7bcf04268d816e835efa621"
    assert(not naive.image.cached(h))
    naive.windows.session = function() return 1 end
    naive.sessions.turns = function()
      return { { items = { {
        kind = "message",
        text = "![Spin](cold_spin2.gif)",
        data = { images = { {
          offset = 24, path = "cold_spin2.gif",
          thumbnail = { graphic = h, width = 1, height = 1, columns = 1, rows = 1, rgba = "AAAA/w==" },
        } } },
      } } } }
    end
  ]])
  cold_viewer:feed(":images<CR>")
  local cold_loaded = false
  for _ = 1, 80 do
    local screen = cold_viewer:screen()
    if screen:find("Space pause", 1, true) and (screen:find("1/2", 1, true) or screen:find("2/2", 1, true)) then
      cold_loaded = true
      break
    end
    cold_viewer:wait(25)
  end
  assert(cold_loaded, "Fullscreen viewer did not animate unrendered persisted GIF\n" .. cold_viewer:screen())

  os.remove("screens/spin.gif")
  os.remove("screens/cold_spin1.gif")
  os.remove("screens/cold_spin2.gif")
end
