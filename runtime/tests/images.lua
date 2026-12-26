-- The CLI test supplies a synthetic project with two screenshots.
local function reply(markdown)
  local app = naive.headless.new({ width = 130, height = 80, cwd = "." })
  app:open("screens")
  app:submit("Review the screenshots")
  app:notify("reply", { session = 1, text = markdown })
  return app
end

local app = reply("![Before](one%20shot.png)\n\n[After](two.PNG)\n\nDone")
local screen = app:screen()
local first = assert(screen:find("Before"))
local top = assert(screen:find("▀", first))
local second = assert(screen:find("After", top), screen)
local bottom = assert(screen:find("▀", second), screen)
assert(screen:find("Done", bottom))
-- A text link and the image below it share the same action dispatcher.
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
-- A click can start a drag, so it leaves the viewer open.
click("▀")
assert(app:screen():find("Esc close"))
-- There is no scale to change without pixels.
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


-- The two files contain identical bytes. The gallery shows them once.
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

-- A terminal with graphics reports its cells, so the viewer knows the scale.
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
-- Observe the plugin boundary. A fit computed for the layout terminal
-- must not become a fixed zoom on another client sharing the frame.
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
-- An icon can fit well above the last preset. Neither direction should
-- jump back to that preset, even on the first step out of automatic fit.
status("1×1 · 48000%")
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

-- Measure the native crop as well as the title. The solid PNGs have the
-- dimensions of a screenshot and a long vertical strip.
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

-- The scale applies to pixels even when the whole icon is smaller than a cell.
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

  -- The pointer is 89.5 cells into the 120-column image. After zooming
  -- it must still point at the same source pixel, to rounding precision.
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
end

local strip = viewer({ 8, 16 }, "iVBORw0KGgoAAAANSUhEUgAAAFAAAA+gAQAAAABFsKbwAAAAQklEQVR4nO3BMQEAAADCoPVPbQ0PoAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAODHAKvgAAGoo1vWAAAAAElFTkSuQmCC")
strip:resize(82, 12)
assert(strip:screen():find("80×4000 · 4%%"), strip:screen())
strip:feed("+")
-- Zoom while the preview is visible. The original should keep that crop.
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

-- Two strips share a line in both text and lists. The click column is local
-- to the list even with a separate pane before it.
local pair = naive.headless.new({ width = 40, height = 8 })
pair:open("/work/example")
pair:lua([[
  local ui = naive.ui
  local pic = { width = 1, height = 2, columns = 1, rows = 2, rgba = "/wAA/wAA//8=" }
  local strip = ui.image_rows(pic, 2, 2)[1]
  local line = { ui.span("|  |  |"), graphics = {
    { column = 1, pixels = strip.pixels }, { column = 4, pixels = strip.pixels },
  } }
  ui.root(function()
    return ui.row {
      ui.text({ line }, { width = 10 }),
      ui.list {
        key = "pair", items = { { id = "both" } },
        render = function() return { line } end,
        on_activate = function(item, column) clicked = column or -1 return item.id end,
      },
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

-- Stop between measurement and decode so even a warm cache exercises both frames.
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
  saved:feed("<Esc><leader>asDesign<CR>")
  -- The screenshot is on the older page, which can arrive after the reply.
  -- Watch the same first pixel for the placeholder and the decoded image.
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

-- The fallback and native placement must end on the same row, even when
-- half-block rounding would add a row or the terminal has taller cells.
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
end
