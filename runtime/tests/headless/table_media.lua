local app = naive.headless.new { width = 88, height = 40 }
app:open("/work/table")
app:lua([[
  naive.g.hide_sidebar = true
  naive.transcript.on_click = function(value) clicked=value end
  naive.transcript.bodies.message = function(item)
    local images = {}
    local text = table.concat(item.chunks)
    for offset in text:gmatch("%]%([^%)]+%)()") do
      local i = #images + 1
      images[i] = {
        offset = offset - 1,
        value = "test:" .. i,
        thumbnail = { width = 160, height = 90, columns = 1, rows = 1, rgba = i == 1 and "/wAA/w==" or "AAD//w==" },
      }
    end
    if text:find("Invalid offsets",1,true) then
      for _, offset in ipairs { 0, 1.5, math.huge } do
        images[#images+1] = {offset=offset,thumbnail=images[1].thumbnail}
      end
    end
    return { format = "markdown", images = images, rows = 5 }
  end
]])
app:submit("Compare")
local md = "| Antes | Ahora |\n|---|---|\n| ![Antes](a.jpg) | ![Ahora](b.jpg) |"
local function reply(text)
  app:notify("reply", { session = app:inspect().session, text = text })
end
local function count(text, pattern)
  local _, n = text:gsub(pattern, "")
  return n
end
local function copies(expected)
  app:wait(20)
  assert(app:inspect().clipboard == expected, tostring(app:inspect().clipboard))
end
local function clicked(i)
  app:lua(("assert(clicked == 'test:%d', tostring(clicked)) clicked = nil"):format(i))
end
local function cursor(line, byte)
  app:lua(([[
    local c = naive.ui.document_state("@window:"..naive.windows.current().id..":naive.history").cursor
    assert(c.line == "%d" and c.byte == %d, naive.json.encode(c))
  ]]):format(line, byte))
end
local strip = ("▀"):rep(18)
local clean = "Antes\tAhora"
local function wide()
  local screen = app:screen()
  local pair = "│ " .. strip .. " │ " .. strip .. " │"
  assert(count(screen, pair) == 5 and count(screen, "▀") == 180, screen)
  assert(count(screen, "Antes") == 1 and count(screen, "Ahora") == 1, screen)
end
reply(md)
wide()
app:click(5, 9)
clicked(1)
app:click(30, 10)
clicked(2)
app:drag(4, 9, 42, 9)
copies(clean)
app:lua("assert(not clicked)")
app:feed("G0<CR>")
clicked(1)
for _, p in ipairs { { 4, 5 }, { 2, 7 }, { 23, 7 }, { 10, 6 }, { 10, 12 } } do
  app:feed("G0")
  app:click(p[1], p[2])
  app:lua("assert(not clicked, clicked)")
end
app:feed("G0l")
cursor(2, 1)
app:feed("h")
cursor(2, 0)
app:feed("$<CR>")
clicked(2)
app:resize(30, 40)
cursor(2, 10)
local narrow = app:screen()
assert(narrow:find("Antes:\n  " .. strip, 1, true) and narrow:find("Ahora:\n  " .. strip, 1, true), narrow)
assert(count(narrow, "▀") == 180, narrow)
app:feed("k")
cursor(2, 4)
app:feed("j")
cursor(2, 10)
app:feed("yy")
copies(clean)
app:resize(88, 40)
wide()
app:feed("0v$y")
copies(clean)
app:feed("gg/Ahora<CR>n")
cursor(2, 6)
app:feed("kVjy")
copies(clean .. "\n" .. clean)
app:feed("<C-j>")
app:submit("Posters")
reply(
  "[Play](movie.mp4)\n\n| A | B | C |\n|---|---|---|\n| ![first](a.jpg) | ![second](b.jpg) | [Ver](c.mp4) |\n| ![third](d.jpg) v1 | ok | ok |"
)
local mixed = app:screen()
local triple = "│ " .. strip .. " │ " .. strip .. " │ " .. strip .. " │"
assert(count(mixed, triple) == 4, mixed)
assert(mixed:find("third v1", 1, true) and mixed:find("Ver", 1, true), mixed)
local after = mixed:sub((assert(mixed:find("Play", 1, true))))
assert(count(after, "▀") == 5 * 5 * 18, after)
assert(after:find(strip, 1, true) < after:find("┌", 1, true), after)

app:feed("<Esc><C-k>Ggk$<CR>")
clicked(4)
app:feed("G<C-j>")
app:submit("Stream")
reply(("context "):rep(2200) .. "\n\n" .. md)
for _ = 1, 60 do
  if app:screen():find("Antes", 1, true) and not app:screen():find("Play", 1, true) then
    break
  end
  app:wait(20)
end
wide()

app:submit("Empty labels")
reply("| Left | Right |\n|---|---|\n| ![](a.jpg) | ![](b.jpg) |")
app:feed("<Esc><C-k>G0gx")
clicked(1)
app:feed("l<CR>")
clicked(2)
app:feed("hgx")
clicked(1)
app:feed("$gx")
clicked(2)
app:feed("yy")
copies("\t")
app:feed("G<C-j>")
app:submit("Check custom offsets")
reply("Invalid offsets\n\n" .. md)
local custom = app:screen()
local start = assert(custom:find("Invalid offsets", 1, true), custom)
assert(count(custom:sub(start), "▀") == 2 * 5 * 18, custom)

local paging = naive.headless.new { width = 88, height = 24 }
paging:open("/work/table")
paging:lua([[
  naive.g.hide_sidebar = true
  naive.transcript.bodies.message = function(item)
    local images = {}
    for offset in table.concat(item.chunks):gmatch("%]%([^%)]+%)()") do
      images[#images + 1] = {
        offset = offset - 1,
        thumbnail = { width = 160, height = 320, columns = 1, rows = 2, rgba = "/wAA/wAA//8=" },
      }
    end
    return { format = "markdown", images = images, rows = 20 }
  end
]])
for i = 1, 3 do
  paging:submit("Turn " .. i)
  paging:notify("reply", {
    session = paging:inspect().session,
    text = "| Before | After |\n|---|---|\n| ![a](a.jpg) | ![b](b.jpg) |\n\nDone " .. i,
  })
end
paging:feed("<Esc><C-k>")
local reached_top = false
for _ = 1, 20 do
  paging:feed("<C-u>")
  if paging:screen():find("Turn 1", 1, true) then
    reached_top = true
    break
  end
end
assert(reached_top, paging:screen())
local reached_bottom = false
for _ = 1, 20 do
  paging:feed("<C-d>")
  if paging:screen():find("Done 3", 1, true) then
    reached_bottom = true
    break
  end
end
assert(reached_bottom, paging:screen())
