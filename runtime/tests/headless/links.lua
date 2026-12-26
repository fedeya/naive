-- Two windows show one reply at other widths and positions. A click in either
-- delivers the file, line and column under the pointer, and opens nothing.
local app = naive.headless.new { width = 130, height = 24 }
app:open("/work/project")
app:lua([[
  -- Count the bundled function without replacing it. It looks for this pattern
  -- once per text.
  calls = 0
  local gmatch = string.gmatch
  function string.gmatch(text, pattern)
    if pattern:find("%b()", 1, true) then calls = calls + 1 end
    return gmatch(text, pattern)
  end
  require("naive.links").register(function(link, position)
    opened = ("%s|%s|%s"):format(link, position.line, position.column)
    return true
  end)
]])

local function calls()
  local count = tonumber(app:lua("=calls"))
  app:lua("calls = 0")
  return count
end

-- Where the first cell of a target is, each time that it shows. A click can
-- move the composer to the other window, so ask again after one.
local function find(text)
  local found, y = {}, 0
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    local at = line:find(text, 1, true)
    while at do
      local before = line:sub(1, at - 1)
      local _, wide = before:gsub("界", "")
      found[#found + 1] = { utf8.len(before) + wide, y }
      at = line:find(text, at + #text, true)
    end
    y = y + 1
  end
  return found
end

local function click(text, nth)
  local at = assert(find(text)[nth], app:screen())
  app:lua("opened = nil")
  app:click(at[1], at[2])
  return app:lua("=opened")
end

local function check(n, nth)
  local opened = click(("src/one%d.rs:%d:7"):format(n, n * 3), nth)
  assert(opened == ('"./src/one%d.rs|%d|7"'):format(n, n * 3), opened .. "\n" .. app:screen())
end

local function reply(word)
  local lines = {}
  for n = 1, 60 do
    lines[#lines + 1] = ("%s 界 %d changes `src/%s%d.rs:%d:7` here."):format(word, n, word, n, n * 3)
  end
  return table.concat(lines, "\n\n")
end

app:submit("Where?")
app:feed("<Esc>")
app:feed(":vsplit<CR>")
app:lua("naive.windows.resize(10)")
calls()
app:notify("reply", { session = 1, text = reply("one") })
app:screen()
assert(calls() == 1)
assert(#find("src/one60.rs") == 2, app:screen())
check(60, 1)
check(60, 2)

-- Scroll one window. The other keeps its place.
app:feed("<C-u><C-u>")
assert(#find("src/one60.rs") == 1, app:screen())
local above = 0
for n = 30, 59 do
  local count = #find(("src/one%d.rs"):format(n))
  for nth = 1, count do
    check(n, nth)
  end
  above = above + count
end
assert(above > 8, app:screen())

-- Without the function a click finds nothing, even though no text changed.
calls()
app:lua("saved = naive.transcript.actions naive.transcript.actions = nil")
assert(click("src/one60.rs", 1) == "nil")
app:lua("naive.transcript.actions = saved")
check(60, 1)
assert(calls() == 1)

-- A plugin can find targets from what its projection saw last. Each window
-- keeps its own, also when the plugin wraps the bundled function.
app = naive.headless.new { width = 132, height = 25 }
app:open("/work/project")
app:lua([[
  local render = naive.transcript.render
  local width
  naive.transcript.render = function(turn, view)
    width = view.width
    local blocks = render(turn, view)
    table.insert(blocks, 1, naive.ui.text("Panel " .. width, { key = "panel" }))
    return blocks
  end
  local find = naive.transcript.actions
  function direct(kind)
    if kind ~= "message" then return {} end
    return { { first = 1, last = 4, value = tostring(width) } }
  end
  function wrapped(kind, text)
    local found = find(kind, text)
    for _, range in ipairs(found) do range.value = tostring(width) end
    return found
  end
  naive.transcript.on_click = function(value) opened = value end
]])
app:submit("Where?")
app:feed("<Esc>:vsplit<CR>")
app:lua("naive.windows.resize(10)")
app:notify("reply", { session = 1, text = "Here src/a.rs:1" })
for name, text in pairs { direct = "Here", wrapped = "src/a.rs:1" } do
  app:lua("naive.transcript.actions = " .. name)
  local panels = {}
  for width in app:screen():gmatch("Panel (%d+)") do
    panels[#panels + 1] = ('"%s"'):format(width)
  end
  assert(#panels == 2 and panels[1] ~= panels[2], app:screen())
  for nth, width in ipairs(panels) do
    local opened = click(text, nth)
    assert(opened == width, name .. " " .. width .. " opened " .. opened)
  end
end
