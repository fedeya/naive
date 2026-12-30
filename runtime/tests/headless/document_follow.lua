local function conversation(size)
  size = size or {}
  local app = naive.headless.new {
    width = size.width or 80,
    height = size.height or 24,
    backend = size.backend or "history",
  }
  app:open("/work/follow")
  app:lua([[
    naive.g.hide_sidebar = true
    function read()
      return naive.ui.document_state("@window:" .. naive.windows.current().id .. ":naive.history")
    end
  ]])
  return app
end

local function lines(name, count)
  local out = {}
  for i = 1, count do
    out[i] = ("%s %02d"):format(name, i)
  end
  return table.concat(out, "\n")
end

local function state(app)
  local out = app:lua([[
    local r = read()
    print(r.follow, r.top_index, r.rows, r.height, r.cursor.item, r.cursor.line, r.cursor.byte)
  ]])
  local follow, top, rows, height, item, line, byte = out:match("(%S+)\t(%S+)\t(%S+)\t(%S+)\t(%S+)\t(%S+)\t(%S+)")
  top, rows, height = tonumber(top), tonumber(rows), tonumber(height)
  return {
    follow = follow == "true",
    ends = top + height - 1 >= rows,
    top = top,
    height = height,
    item = item,
    line = line,
    byte = tonumber(byte),
  }
end

local function expect(app, follow, label)
  local s = state(app)
  assert(s.follow == follow, ("%s: follow is %s\n%s"):format(label, s.follow, app:screen()))
  if follow then
    assert(s.ends, label .. ": following stops above the end\n" .. app:screen())
  end
  return s
end

local function row(app, text)
  local y = 0
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    local x = line:find(text, 1, true)
    if x then
      return y, utf8.len(line:sub(1, x - 1))
    end
    y = y + 1
  end
end

local function shown(app, text, label)
  return assert(row(app, text), ("%s: %q is out of sight\n%s"):format(label, text, app:screen()))
end

local function hidden(app, text, label)
  assert(not row(app, text), ("%s: %q is still on screen\n%s"):format(label, text, app:screen()))
end

local function working(size)
  local app = conversation(size)
  app:submit("Start")
  app:notify("append", { text = lines("reply", 60) })
  app:feed("<Esc><C-k>G")
  return app
end

local serial = 0
local function chased(app, label)
  serial = serial + 1
  app:notify("append", { text = "\n" .. lines("more", 4) .. "\nfresh " .. serial })
  shown(app, "fresh " .. serial, label)
  hidden(app, "New messages", label)
  expect(app, true, label)
end

local function gesture(app, how, text)
  if how == "click" then
    local y, x = row(app, text)
    app:click(x, y)
  else
    app:feed(how)
  end
end

for _, how in ipairs { "<CR>", "za", "click" } do
  for _, spot in ipairs { "tail", "above" } do
    for _, count in ipairs { 5, 40 } do
      local label = ("%s %s %d"):format(how, spot, count)
      local app = conversation()
      app:submit("Start")
      app:notify("append", { text = lines("reply", 60) })
      app:notify("tool", { id = "read", title = "Read  cache.rs", text = lines("body", count) })
      if spot == "above" then
        app:notify("tool", { id = "next", title = "Grep  needle", text = "match" })
      end
      app:feed("<Esc><C-k>G" .. (spot == "above" and how ~= "click" and "[i" or ""))
      hidden(app, "body 01", label)
      gesture(app, how, "Read  cache.rs")
      local s = state(app)
      local header = shown(app, "Read  cache.rs", label)
      assert(shown(app, "body 01", label) == header + 1, app:screen())
      if count == 5 then
        shown(app, "body 05", label)
      else
        assert(header == 0, label .. ": the header takes the top row\n" .. app:screen())
        shown(app, ("body %02d"):format(s.height - 1), label)
        expect(app, false, label)
        app:notify("append", { text = " streamed\n" .. lines("more", 9) })
        app:notify("tool", { id = "last", title = "Edit  cache.rs", text = "patch" })
        assert(row(app, "Read  cache.rs") == 0, label .. ": output moves the fold\n" .. app:screen())
      end
      if count == 5 and (spot == "tail" or how == "click") then
        expect(app, true, label)
      end
      gesture(app, how, "Read  cache.rs")
      hidden(app, "body 01", label .. " closed")
      local closed = state(app)
      assert(closed.item:find("item/%d+:read"), label .. ": the cursor leaves the header")
      if count == 5 or spot == "tail" then
        assert(closed.ends, label .. ": rows below the end\n" .. app:screen())
      end
      if spot == "tail" and count == 5 or how == "click" then
        chased(app, label .. " closed")
      end
    end
  end
end

for _, keys in ipairs { "j", "gj", "<Down>", "<C-d>", "<C-f>", "}" } do
  local app = working()
  app:feed(keys == "}" and "gg" or "kkk")
  expect(app, false, keys .. " after moving up")
  for _ = 1, 8 do
    app:feed(keys)
  end
  expect(app, true, keys .. " reaches the end")
  chased(app, keys)

  app:feed("G$")
  local s = expect(app, false, keys .. " after $")
  assert(s.byte > 0 and s.ends)
  app:feed(keys)
  expect(app, true, keys .. " at the last row")
  chased(app, keys .. " at the last row")

  app:feed("Gv" .. keys)
  expect(app, false, keys .. " in visual mode")
end

local app = working()
for _, keys in ipairs { "h", "l", "w", "b", "$", "0" } do
  app:feed("G$")
  local before = state(app)
  app:feed(keys)
  local after = expect(app, false, keys)
  assert(after.line == before.line and (after.byte > 0 or keys == "0" or keys == "b"), keys)
  app:notify("append", { text = "." })
  local s = state(app)
  assert(s.line == after.line and s.byte == after.byte, keys .. " loses its column")
end

app = working()
app:feed("k")
local held = expect(app, false, "k")
app:notify("append", { text = "\n" .. lines("more", 9) })
assert(state(app).top == held.top and state(app).line == held.line)
shown(app, "New messages", "k")
app:feed("G")
chased(app, "G")
app:scroll(10, 5, "up")
held = expect(app, false, "wheel up")
app:notify("append", { text = "\n" .. lines("more", 9) })
assert(state(app).top == held.top)
for _ = 1, 9 do
  app:scroll(10, 5, "down")
end
chased(app, "wheel down")

app = conversation { width = 40 }
app:submit("Start")
app:notify("append", { text = ("word "):rep(150) })
app:feed("<Esc><C-k>")
app:scroll(10, 5, "up")
expect(app, false, "narrow")
app:resize(120, 24)
expect(app, true, "widened")
app:resize(40, 24)
chased(app, "narrow again")
app:scroll(10, 5, "up")
app:resize(40, 60)
expect(app, true, "taller")
app:resize(40, 24)
app:feed("k")
app:resize(120, 24)
expect(app, false, "widened with an explicit cursor")

app = working { width = 100 }
for _, from in ipairs { "conversation", "composer" } do
  app:feed("G" .. (from == "composer" and "<C-j>" or ""))
  app:click(6, 3)
  local s = expect(app, true, "click from the " .. from)
  assert(s.line ~= "60" and app:lua("=read().focused") == "true")
  chased(app, "click from the " .. from)
end
app:feed("k")
local y, x = row(app, "fresh " .. serial)
app:click(x, y)
chased(app, "click on the last row")
app:drag(2, 4, 8, 4)
app:wait(20)
expect(app, true, "drag")
chased(app, "drag")
app:feed("kkk")
app:click(6, 3)
expect(app, false, "click while reading")

for _, keys in ipairs { "j", "gj", "<Down>", "<C-d>", "<C-f>" } do
  app = working()
  local from = row(app, "reply 59")
  app:click(4, from)
  assert(expect(app, true, "click above the last row").line == "59")
  app:feed(keys)
  assert(expect(app, true, keys .. " after a click").line == "60", keys)
  app:notify("append", { text = "\n" .. lines("later", 30) })
  shown(app, "later 30", keys .. " after a click")
  expect(app, true, keys .. " after a click and more output")
end
app = working()
app:click(4, (row(app, "reply 55")))
app:feed("j")
assert(expect(app, false, "j above the last row").line == "56")

app = working()
app:notify("finish", {})
app:feed("gg")
expect(app, false, "gg")
app:feed("iNext question<CR>")
expect(app, true, "submit")
shown(app, "› Next question", "submit")
chased(app, "submit")
app:feed("<Esc><C-k>gg<C-j>i draft")
app:notify("append", { text = " background" })
app:feed("<Esc>dd")
expect(app, false, "clearing a draft")
app:notify("finish", {})
app:feed("<C-k>gg")
app:lua([[naive.sessions.follow_up(1, "Scheduled check", { origin = { kind = "schedule" } })]])
held = expect(app, false, "scheduled prompt")
app:notify("append", { text = lines("scheduled", 30) })
assert(state(app).top == held.top)
app:notify("finish", {})
app:feed("gg<C-j>iQuestion<Esc><C-k>gg")
app:feed("vj<C-j>i<CR>")
app:lua("assert(read().anchor and not read().follow)")

app = working { backend = "steering" }
app:feed("ggiAlso check this<Esc>")
app:lua([[naive.sessions.steer(1, "Background report", { origin = { kind = "message" } })]])
expect(app, false, "background message")
app:notify("settle", {})
app:feed("i<CR>")
expect(app, true, "message into the running turn")
shown(app, "Also check this", "message into the running turn")

app = conversation()
app:lua([[
  strip = 0
  naive.transcript.footer = function()
    local rows = {}
    for i = 1, strip do rows[i] = "strip " .. i end
    return rows
  end
]])
app:submit("Start")
app:notify("append", { text = lines("reply", 60) })
app:feed("<Esc><C-k>")
local tall = expect(app, true, "no strip")
for _, height in ipairs { 2, 5, 1, 0, 3 } do
  app:lua(("strip = %d; naive.ui.redraw()"):format(height))
  local s = expect(app, true, "strip " .. height)
  assert(s.height == tall.height - height, s.height)
  shown(app, "reply 60", "strip " .. height)
end
app:notify("append", { text = "\n\n## Heading\n\n| A | B |\n| - | - |\n| 1 | 2 |\n\n```lua\nprint(1)\n```" })
for i = 1, 30 do
  app:notify("append", { text = (i % 5 == 0 and "\n\n- item " or " word ") .. i })
  app:wait(5)
  expect(app, true, "delta " .. i)
end

for _, follow in ipairs { "false", "true" } do
  for _, how in ipairs { "<CR>", "za", "click" } do
    for _, count in ipairs { 5, 40 } do
      local label = ("generic %s %s %d"):format(follow, how, count)
      local doc = naive.headless.new { width = 60, height = 12 }
      doc:open("/work/generic")
      doc:lua(([[
        local resource = naive.resources.create { title = "Log", render = function() end }
        log = naive.buffers.get_or_create(resource, "log")
        local items = {}
        for i = 1, 30 do items[i] = { id = "row" .. i, lines = { { id = "1", text = "Row " .. i } } } end
        items[31] = { id = "head", foldable = true, folded = true, lines = { { id = "1", text = "Header" } } }
        items[32] = { id = "part", parent = "head", lines = { { id = "1", text = "Part" } } }
        for i = 1, %d do
          items[32 + i] = { id = "body" .. i, parent = i %% 2 == 0 and "part" or "head",
            lines = { { id = "1", text = ("body %%02d"):format(i) } } }
        end
        items[#items + 1] = { id = "end", lines = { { id = "1", text = "Footer" } } }
        log:replace(items)
        naive.keymap.set("n", "<CR>", function(ctx)
          ctx.reader:fold(ctx.target.item, not ctx.reader:folded(ctx.target.item))
        end, { buffer = log, target = "item" })
        naive.ui.root(function()
          return naive.ui.document { key = "log", buffer = log, follow = %s, activate_on_click = true }
        end)
        function read() return naive.ui.document_state("log") end
      ]]):format(count, follow))
      doc:feed("Gk")
      hidden(doc, "body 01", label)
      gesture(doc, how, "Header")
      local header = shown(doc, "Header", label)
      assert(shown(doc, "body 01", label) == header + 2, doc:screen())
      if count == 5 then
        shown(doc, "body 05", label)
      else
        assert(header == 0, doc:screen())
      end
      assert(state(doc).item == "head")
      gesture(doc, how, "Header")
      hidden(doc, "body 01", label)
      assert(state(doc).item == "head" and state(doc).ends, doc:screen())
    end
  end
end

local function activity_row(app, label)
  local frames = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏"
  for _, y, symbol in app:cells() do
    if symbol ~= "" and frames:find(symbol, 1, true) then return y end
  end
  error(label .. ": activity spinner is out of sight\n" .. app:screen())
end

app = conversation { width = 110 }
app:lua("naive.g.hide_sidebar = false")
app:submit("Start")
app:notify("append", { text = "Reply" })
local function shades()
  local footer = activity_row(app, "footer colors")
  local out = {}
  for column, y, _, _, bg in app:cells() do
    if column == 100 and (y == 3 or y == footer or y == footer + 1) then
      out[#out + 1] = bg
    end
  end
  assert(#out == 3)
  return table.unpack(out)
end
local base = app:lua("=naive.ui.highlight.get('base').bg"):match("#%x+")
for _, keys in ipairs { "<Esc><C-k>", "<C-j>" } do
  app:feed(keys)
  local document, strip, blank = shades()
  assert(document == base and strip == base and blank == base, document .. strip .. blank)
end
app:feed("<C-h>")
local document, strip, blank = shades()
assert(document ~= base and strip == document and blank == document, document .. strip .. blank)
app:feed("<C-l>:vsplit<CR>")
document, strip = shades()
assert(document == base and strip == base)
local column = app:lua("=naive.windows.current().id")
app:feed("<C-h>")
assert(app:lua("=naive.windows.current().id") ~= column)
document, strip, blank = shades()
assert(document ~= base and strip == document and blank == document, document .. strip .. blank)

for _, from in ipairs { "tail", "kkkk", "gg" } do
  for _, height in ipairs { 14, 20 } do
    local label = ("three-line prompt from %s at %d"):format(from, height)
    app = conversation { height = height }
    app:submit("Start")
    app:notify("append", { text = lines("reply", 60) })
    app:notify("finish", {})
    app:feed("<Esc><C-k>G" .. (from == "tail" and "" or from) .. "<C-j>i")
    app:lua([[naive.sessions.set_draft(1, "first line\nsecond line\nthird line")]])
    app:feed("<CR>")
    expect(app, true, label)
    local first = shown(app, "› first line", label)
    assert(shown(app, "second line", label) == first + 1, app:screen())
    assert(shown(app, "third line", label) == first + 2, app:screen())
    local footer = activity_row(app, label)
    assert(footer > first + 3, label .. ": the prompt loses its bottom padding\n" .. app:screen())
    local fill, padding, reply
    for column, y, _, _, bg in app:cells() do
      if column == 70 then
        if y == first then
          fill = bg
        elseif y == first + 3 then
          padding = bg
        elseif y == first - 3 then
          reply = bg
        end
      end
    end
    assert(fill == padding and fill ~= reply, label .. ": the prompt box is cut\n" .. app:screen())
    app:feed("<Esc>")
    chased(app, label)
  end
end

app = conversation { height = 30 }
for i = 1, 40 do
  app:submit(("Question %02d"):format(i))
  app:notify("append", { text = "Answer " .. i })
  app:notify("finish", {})
end
app:feed("<Esc><C-k>")
app:submit("Long")
local long = {}
for i = 1, 4000 do
  long[i] = ("Paragraph **%d** with `code`"):format(i)
end
app:notify("append", { text = table.concat(long, "\n\n") })
app:notify("finish", {})
app:feed("k")
app:resize(79, 30)
for _ = 1, 300 do
  app:scroll(10, 5, "up")
  if row(app, "› Question 01") then
    break
  end
  app:wait(1)
end
shown(app, "› Question 01", "wheel while the newest reply is still laying out")

app = conversation { height = 20 }
for i = 1, 40 do
  app:submit(("Question %02d"):format(i))
  app:notify("append", { text = lines("Answer " .. i, 3 + i % 9) })
  app:notify("finish", {})
end
for _, steps in ipairs { 1, 6 } do
  app:feed("<Esc><C-k>gg")
  shown(app, "› Question 01", "gg")
  local seen = 1
  for _ = 1, 400 do
    if state(app).follow then
      break
    end
    for _ = 1, steps do
      app:scroll(10, 5, "down")
    end
    for number in app:screen():gmatch("› Question (%d+)") do
      seen = math.max(seen, tonumber(number))
    end
  end
  assert(seen == 40, ("the wheel stalls at turn %d in steps of %d\n%s"):format(seen, steps, app:screen()))
  expect(app, true, "wheel down from the first turn")
end

app = conversation { height = 20 }
for i, name in ipairs { "alpha", "beta", "gamma" } do
  if i > 1 then
    app:lua([[naive.sessions.create { cwd = "/work/follow" }]])
  end
  app:submit("Ask " .. name)
  app:notify("append", { text = lines(name, 60) })
  app:notify("tool", { id = "read", title = "Read  " .. name, text = "body" })
  app:notify("finish", {})
end
app:feed("<Esc><C-k>gg20j")
local place = "local r = read() print(r.top.item, r.top.line, r.follow)"
local kept = app:lua(place)
app:lua("naive.sessions.focus(1)")
app:feed("<C-w>v")
app:feed("<Esc><C-k>gg")
expect(app, false, "scrolled up in the first conversation")
app:lua("naive.sessions.focus(2)")
app:wait(20)
shown(app, "beta 60", "a conversation this window never showed")
expect(app, true, "a conversation this window never showed")
app:lua("naive.sessions.focus(1)")
app:wait(20)
expect(app, false, "back to the first conversation")
app:lua("naive.sessions.focus(3)")
app:wait(20)
expect(app, false, "a saved position")
local got = app:lua(place)
assert(got == kept, ("a saved position moves from %s to %s\n%s"):format(kept, got, app:screen()))

app = conversation { height = 20 }
for i = 1, 5 do
  app:submit("Question " .. i)
  app:notify("append", { text = lines("answer", i + 1) })
  app:notify("finish", {})
end
app:feed("<Esc><C-k>")
for _, direction in ipairs { "up", "down" } do
  for i = 1, 20 do
    app:scroll(10, 5, direction)
    local screen = app:screen()
    app:lua("naive.ui.redraw()")
    local label = ("redraw after %d steps %s"):format(i, direction)
    assert(app:screen() == screen, label .. "\n" .. screen .. "\n" .. app:screen())
  end
  if direction == "up" then
    assert(row(app, "› Question 1") == 1, app:screen())
  end
end
