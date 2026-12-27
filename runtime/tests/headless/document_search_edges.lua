local failures = {}

local function case(name, run)
  local app = naive.headless.new { width = 60, height = 24 }
  app:open("/work/edges")
  app:feed("<Esc>")
  app:lua([[
    ui = naive.ui
    local res = naive.resources.create { render = function() end }
    doc = naive.buffers.get_or_create(res, "report")
    other = naive.buffers.get_or_create(res, "other")
    other:replace { { id = "text", lines = { { id = "1", text = "Nothing here" } } } }
    lines = {}
    for i = 1, 60 do lines[i] = { id = tostring(i), text = "row " .. i } end
    lines[10].text, lines[30].text, lines[50].text = "Needle one", "Needle two", "Needle three"
    items = {
      { id = "text", lines = lines },
      { id = "grid", markdown_table = "| Name | Link |\n|---|---|\n| first | Zebra |" },
    }
    doc:replace(items)
    naive.keymap.set({ "n", "x" }, "X", function(ctx) at = ctx end, { buffer = doc })
    function where() return at.mode .. ":" .. at.cursor.item .. "/" .. at.cursor.line .. "/" .. at.cursor.byte end
    shown = true
    ui.root(function()
      if columns then
        return ui.row { ui.document { key = "root", buffer = doc, width = columns }, ui.text({ "beside" }) }
      end
      if shown then return ui.document { key = "root", buffer = doc } end
      return ui.document { key = "other", buffer = other }
    end)
  ]])
  local function press(keys)
    app:feed(keys)
    app:wait(20)
  end
  local function at(expected)
    press("X")
    local got = app:lua("=where()")
    assert(got:find(expected, 1, true), got .. " instead of " .. expected)
  end
  local function find(text)
    local y = 0
    for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
      local x = line:find(text, 1, true)
      if x then
        return utf8.len(line:sub(1, x - 1)), y
      end
      y = y + 1
    end
    error(text .. " is not on screen\n" .. app:screen())
  end
  local function cell(x, y)
    for col, row, _, fg, bg in app:cells() do
      if col == x and row == y then
        return fg, bg
      end
    end
  end
  local ok, err = pcall(run, app, press, at, find, cell)
  if not ok then
    failures[#failures + 1] = name .. ": " .. tostring(err):sub(1, 400)
  end
end

for _, change in ipairs {
  'doc:patch(doc.revision, { removed = { "grid" } })',
  "doc:replace(items)",
  'naive.keymap.set("n", "Z", function() end, { buffer = doc })',
} do
  case("an action rejects a frame that is out of date after " .. change, function(app, press, at)
    app:lua(([[
      %s
      called = false
      result, why = ui.document_action("root", function(ctx) called = ctx.document:find("Zebra") end)
      assert(result == false and why == "stale" and called == false, tostring(result))
    ]]):format(change))
    app:wait(20)
    app:lua([[assert(ui.document_action("root", function(ctx) called = true end) and called)]])
  end)
end

case("an action accepts navigation that is waiting for a frame", function(app, press, at)
  app:lua([[
    for _, query in ipairs { "one", "two" } do
      assert(ui.document_action("root", function(ctx) ctx.reader:move(ctx.document:find(query)) end))
    end
  ]])
  app:wait(20)
  at("n:text/30/7")
end)

for _, keys in ipairs { "<Esc>", "<CR>", "o<Esc>" } do
  case("a prompt cannot reach the reader that replaced its own after " .. keys, function(app, press, at)
    press("gg20j/Needle")
    app:lua("shown = false; ui.redraw()")
    app:wait(20)
    app:lua("shown = true; ui.redraw()")
    app:wait(20)
    press(keys)
    app:lua([[assert(ui.document_action("root", function(ctx) at = ctx end))]])
    local got = app:lua("=where()")
    assert(got:find("n:text/1/0", 1, true), got)
    press("<Esc>")
    press("n")
    assert(app:screen():find("No previous search", 1, true), app:screen())
  end)
end

for keys, line in pairs { ["<Esc>"] = 1, ["<CR>"] = 10 } do
  case(keys .. " waits for a document that just changed", function(app, press, at)
    press("gg/Needle")
    app:lua([[
      act, calls = ui.document_action, 0
      ui.document_action = function(...)
        calls = calls + 1
        if calls == 1 then doc:replace(items) end
        return act(...)
      end
    ]])
    press(keys)
    app:wait(60)
    app:lua("ui.document_action = act; assert(calls == 2, calls)")
    at("n:text/" .. line .. "/0")
  end)
end

for name, remove in pairs {
  removed = "table.remove(lines, 5); doc:replace(items)",
  replaced = 'for i = 1, 9 do lines[i].id = "new" .. i end; doc:replace(items)',
} do
  case("Enter keeps the previewed match when the origin was " .. name, function(app, press, at)
    press("gg4j/Needle")
    app:lua(remove)
    app:wait(20)
    press("<CR>")
    at("n:text/10/0")
  end)
  case("backward search keeps its match when the origin was " .. name, function(app, press, at)
    press("gg4j?Needle")
    app:lua(remove)
    app:wait(20)
    press("<CR>")
    at("n:text/50/0")
  end)
end

case("Enter keeps the previewed match when the origin was folded", function(app, press, at)
  app:lua([[
    items = {
      { id = "group", lines = { { id = "1", text = "Group" } } },
      { id = "child", parent = "group", lines = { { id = "1", text = "inside" } } },
      { id = "after", lines = { { id = "1", text = "Needle one" }, { id = "2", text = "Needle two" } } },
    }
    doc:replace(items)
  ]])
  press("ggj/Needle")
  app:lua([[ui.document_action("root", function(ctx) ctx.reader:fold("group", true) end)]])
  app:wait(20)
  assert(not app:screen():find("inside", 1, true), app:screen())
  press("<CR>")
  at("n:after/1/0")
  press("gg/two<Esc>")
  at("n:group/1/0")
end)

case("a selection survives an update inside the previewed range", function(app, press, at)
  press("ggv/Needle")
  app:lua([[lines[2].text = "changed"; doc:replace(items)]])
  app:wait(20)
  press("<CR>")
  at("x:text/10/0")
  app:lua([[assert(at.anchor.line == "1" and at.shape == "character")]])
  press("<Esc>ggv/Needle")
  app:lua([[lines[1].text = "changed"; doc:replace(items)]])
  app:wait(20)
  press("<CR>")
  at("n:text/10/0")
end)

case("a table without a visible header has no match there", function(app, press, at)
  press("gg/Name<CR>")
  at("n:grid/1/0")
  app:lua("columns = 12; ui.redraw()")
  app:wait(20)
  assert(app:screen():find("Name: first", 1, true), app:screen())
  press("gg/Name<CR>")
  at("n:text/1/0")
  press("gg/Zebra<CR>")
  at("n:grid/2/6")
end)

case("an image label matches whole graphemes", function(app, press, at)
  app:lua([[
    items[2] = { id = "photo", lines = { { id = "p", media = { width_px = 8, height_px = 8, max_rows = 2, alt = "👩‍💻 e\u{301}" } } } }
    doc:replace(items)
  ]])
  app:wait(20)
  app:lua([[
    ui.document_action("root", function(ctx)
      for _, query in ipairs { "👩", "💻", "e", "\u{301}" } do
        assert(ctx.document:find(query) == nil or ctx.document:find(query).item ~= "photo", query)
      end
      for _, query in ipairs { "👩‍💻", "e\u{301}" } do
        assert(ctx.document:find(query).item == "photo", query)
      end
    end)
  ]])
end)

case("wheel scrolling that moves the cursor clears the matches", function(app, press, at, find, cell)
  press("gg/Needle<CR>")
  local _, plain = cell(20, 9)
  local x, y = find("Needle one")
  app:scroll(5, 5, "down")
  app:wait(20)
  x, y = find("Needle one")
  local _, mark = cell(x + 1, y)
  assert(mark ~= select(2, cell(x + 8, y)), "the cursor is still in view")
  for _ = 1, 6 do
    app:scroll(5, 5, "down")
    app:wait(20)
  end
  x, y = find("Needle two")
  _, mark = cell(x + 1, y)
  assert(mark == select(2, cell(x + 8, y)), "the cursor moved")
end)

case("a selection keeps its text color over the current match", function(app, press, at, find, cell)
  press("ggV/Needle<CR>")
  local x, y = find("Needle one")
  at("x:text/10/0")
  local fg, bg = cell(x + 2, y)
  local text, shade = cell(x + 7, y)
  assert(
    fg == text and bg == shade,
    tostring(fg) .. " on " .. tostring(bg) .. " instead of " .. text .. " on " .. shade
  )
end)

case("a streamed message keeps its search while it grows", function(app, press, at, find, cell)
  app:lua([[
    stream = naive.buffers.markdown { prefix = "m:", width = 60 }
    doc:replace {}
    function pull()
      local patch, done = stream:poll(1)
      if patch then assert(doc:patch(doc.revision, patch)) end
      if not done then naive.defer(1, pull) end
    end
    stream:append("Intro\n\nNeedle **one**\n\n| Name | Link |\n|---|---|\n| first | Needle |\n\n")
    pull()
  ]])
  app:wait(100)
  press("ggX")
  local first = app:lua("=where()")
  press("/Needle")
  app:lua([[stream:append("Needle three\n\nEnd"); pull()]])
  app:wait(100)
  assert(app:screen():find("Needle three", 1, true), app:screen())
  press("<Esc>")
  at(first)
  press("/Needle<CR>")
  local x, y = find("Needle one")
  local _, cursor = cell(x, y)
  local _, mark = cell(x + 1, y)
  local _, plain = cell(x + 7, y)
  assert(cursor ~= mark and mark ~= plain, "expected a cursor and a match")
  local _, above = cell(x + 1, y - 1)
  assert(above == plain, "the row above the paragraph is marked")
  press("nX")
  app:lua([[assert(at.cursor.source_byte, "expected the table cell")]])
  press("nX")
  app:lua([[
    assert(ui.document_action("root", function(ctx)
      local text = ctx.document:slice(ctx.cursor, ctx.document:find("three"))
      assert(text == "Needle ", text)
    end))
    for i = 1, 40 do stream:append("\n\nParagraph " .. i) end
    pull()
  ]])
  app:wait(100)
  press("gg")
  local above
  for _ = 1, 12 do
    app:scroll(5, 5, "down")
    app:wait(20)
    above = app:screen()
    if above:find("^ *\n *Paragraph") then
      break
    end
  end
  assert(above:find("^ *\n *Paragraph"), above)
  press("/Paragraph 30")
  assert(app:screen():find("Paragraph 30", 1, true), app:screen())
  press("<Esc>")
  assert(app:screen() == above, app:screen())
  app:lua("stream:close()")
end)

local function line(app, y)
  local rows = {}
  for row in (app:screen() .. "\n"):gmatch("(.-)\n") do
    rows[#rows + 1] = row
  end
  return rows[y + 1]
end

case("the search bar is one bright row with no labels", function(app, press, _, find, cell)
  local x, y = find("row 12")
  local fg, bg = cell(x, y)
  local _, above = cell(40, 21)
  press("/row")
  assert(line(app, 22):find("^ / row *$"), app:screen())
  for _, label in ipairs { "Search", "Enter", "Esc", "No matches", "╭" } do
    assert(not app:screen():find(label, 1, true), label .. "\n" .. app:screen())
  end
  local _, bar = cell(59, 22)
  assert(bar ~= bg and bar == select(2, cell(0, 22)), "the bar does not fill its row")
  local open_fg, open_bg = cell(x + 5, y)
  assert(fg == open_fg and bg == open_bg, "the document is dimmed")
  assert(select(2, cell(40, 21)) == above and select(2, cell(40, 23)) == bg, "the bar is taller than one row")
  press("zzz")
  assert(line(app, 22):find("^ / rowzzz +No matches ?$"), app:screen())
  press("<Esc>?Needle")
  assert(line(app, 22):find("^ %? Needle *$"), app:screen())
end)

case("the search bar steps above a match on its row", function(app, press)
  assert(line(app, 22):find("^row 23"), app:screen())
  press("/row 23")
  assert(line(app, 21):find("^ / row 23"), app:screen())
  assert(line(app, 22):find("^row 23"), app:screen())
end)

case("the search bar stands out from a bright document in every scheme", function(app, press, _, find, cell)
  app:lua([[
    names = {}
    for name in pairs(require("naive.ui.schemes")) do names[#names + 1] = name end
    table.sort(names)
  ]])
  assert(app:lua("=#names") == "13", app:lua("=#names"))
  local function rgb(hex)
    return tonumber(hex:sub(2, 3), 16), tonumber(hex:sub(4, 5), 16), tonumber(hex:sub(6, 7), 16)
  end
  for i = 1, 13 do
    app:lua(("naive.colorscheme(names[%d])"):format(i))
    app:wait(20)
    local x, y = find("row 12")
    local _, before = cell(x, y)
    press("/zzz")
    local _, page = cell(x, y)
    local _, bar = cell(30, 22)
    local r, g, b = rgb(page)
    local u, v, w = rgb(bar)
    local distance = math.abs(r - u) + math.abs(g - v) + math.abs(b - w)
    local name = app:lua(("=names[%d]"):format(i))
    assert(page == before, name .. " dims the document")
    assert(distance >= 48, name .. ": the bar and the document differ by " .. distance)
    press("<Esc>")
  end
end)

assert(#failures == 0, "\n" .. table.concat(failures, "\n"))
