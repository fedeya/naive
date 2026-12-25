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
