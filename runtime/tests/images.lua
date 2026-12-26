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
zoom:feed(":images<CR>")
local function status(text)
  assert(zoom:screen():find(text, 1, true), zoom:screen())
end
-- A small image keeps its size, and nothing overflows until it is much larger.
status("1×1 · 100%")
zoom:feed("-")
status("1×1 · 100%")
zoom:feed("+")
status("1×1 · 150%")
zoom:feed("2")
status("1×1 · 200%")
zoom:feed("=")
status("1×1 · 300%")
zoom:feed("h")
status("Image 1/2")
status("1×2 · 100%")
zoom:scroll(40, 15, "up")
status("1×2 · 110%")
zoom:scroll(40, 15, "down")
zoom:scroll(40, 15, "down")
status("1×2 · 100%")
zoom:resize(40, 20)
status("browse   Esc close")
assert(not zoom:screen():find("zoom"), zoom:screen())
zoom:feed("q")
status("Done")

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
