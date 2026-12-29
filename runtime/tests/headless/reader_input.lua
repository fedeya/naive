local failures = {}
local function case(name, run)
  local ok, err = pcall(run)
  if not ok then
    failures[#failures + 1] = name .. ": " .. tostring(err)
  end
end

local HELPERS = [[
  ui = naive.ui
  function read(name)
    return assert(ui.document_state(name or "root"), "no reader")
  end
  function where(name)
    local c = assert(read(name).cursor, "no cursor")
    return c.item .. "/" .. c.line .. "/" .. c.byte
  end
]]

local function press(app, keys)
  app:feed(keys)
  app:wait(20)
end

local function report(lua)
  local app = naive.headless.new { width = 60, height = 24 }
  app:open("/work/report")
  app:feed("<Esc>")
  app:lua(HELPERS .. [[
    resource = naive.resources.create {
      render = function(win) return ui.document { key = "page", buffer = win.primary } end,
    }
    doc = naive.buffers.get_or_create(resource, "report")
  ]] .. lua)
  return app
end

local function at(app, name)
  return (app:lua(("print(where(%s))"):format(name and ("%q"):format(name) or "")):gsub("\n", ""))
end

local function trail(app, keys, count, name)
  local out = { at(app, name) }
  for _ = 1, count do
    press(app, keys)
    out[#out + 1] = at(app, name)
  end
  return table.concat(out, " ")
end

local TABLE = [[
  doc:replace {
    { id = "intro", lines = { { id = "1", text = "First" }, { id = "2", text = "Second" } } },
    { id = "card", gap = 2, padding_top = 1, padding_bottom = 1, lines = { { id = "1", text = "Card" } } },
    { id = "grid", gap = 1, markdown_table = "| Name | Size |\n|---|---|\n| one | two |\n| six | ten |" },
    { id = "end", gap = 1, lines = { { id = "1", text = "Last" } } },
  }
  ui.root(function() return ui.document { key = "root", buffer = doc, start = "top" } end)
]]

case("arrows make the same stops as j and k", function()
  local keys, arrows = report(TABLE), report(TABLE)
  for _, pair in ipairs { { "j", "<Down>" }, { "k", "<Up>" } } do
    local want, got = trail(keys, pair[1], 9), trail(arrows, pair[2], 9)
    assert(want == got, pair[2] .. " " .. got .. "\nnot " .. want)
  end
  press(arrows, "gg")
  local seen, stops = {}, 0
  for _ = 1, 9 do
    local position = at(arrows)
    if not seen[position] then
      seen[position], stops = true, stops + 1
    end
    press(arrows, "<Down>")
  end
  assert(stops == 7, stops .. " stops for seven rows of text")
end)

case("arrows extend a selection", function()
  local app = report(TABLE)
  press(app, "ggV<Down><Down>y")
  local got = app:lua("print(naive.registers.get().text)"):gsub("\n$", "")
  assert(got == "First\nSecond\nCard", got)
end)

case("Home and End reach both ends", function()
  local app = report(TABLE)
  press(app, "<End>")
  assert(at(app):find("^end/1/"), at(app))
  press(app, "<Home>")
  assert(at(app):find("^intro/1/"), at(app))
end)

local LOG = [[
  lines = {}
  for i = 1, 60 do lines[i] = { id = tostring(i), text = "row " .. i } end
  doc:replace { { id = "log", lines = lines } }
  function add()
    lines[#lines + 1] = { id = tostring(#lines + 1), text = "row " .. #lines + 1 }
    doc:replace { { id = "log", lines = lines } }
  end
  ui.root(function() return ui.document { key = "root", buffer = doc, follow = true } end)
]]

case("End resumes following a live report", function()
  local app = report(LOG)
  app:lua("assert(read().follow)")
  press(app, "<Home>")
  app:lua("assert(not read().follow and read().top.line == '1', read().top.line)")
  press(app, "<End>")
  app:lua("assert(read().follow, 'End left the tail')")
  app:lua("add()")
  app:wait(20)
  assert(app:screen():find("row 61", 1, true), app:screen())
  press(app, "<Up>")
  app:lua("assert(not read().follow, 'an arrow keeps following')")
end)

local function history(turns)
  local app = naive.headless.new { width = 80, height = 20 }
  app:open("/work/paging")
  app:lua(HELPERS .. [[
    naive.g.hide_sidebar = true
    naive.notify = function() end
    local plain = read
    function read() return plain("@window:" .. naive.windows.current().id .. ":naive.history") end
  ]])
  turns(app)
  app:feed("<Esc><C-k>")
  return app
end

local function pages(app)
  for i = 1, 60 do
    local body = {}
    for j = 1, 8 do
      body[j] = ("Answer %03d line %d"):format(i, j)
    end
    app:submit(("Question %03d"):format(i))
    app:notify("reply", { session = 1, text = table.concat(body, "\n") })
  end
end

case("Home and End cross deferred pages of a conversation", function()
  local app = history(pages)
  press(app, "<End>")
  app:lua("assert(read().follow)")
  local last = at(app)
  press(app, "<Home>")
  assert(app:screen():find("Question 001", 1, true), app:screen())
  app:lua("assert(not read().follow)")
  local first = at(app)
  press(app, "ggG<Home>")
  assert(at(app) == first, at(app) .. " instead of " .. first)
  press(app, "<End>")
  assert(app:screen():find("Answer 060 line 8", 1, true), app:screen())
  app:lua("assert(read().follow, 'End left the tail')")
  assert(at(app) == last, at(app) .. " instead of " .. last)
  app:submit("Question 061")
  app:notify("reply", { session = 1, text = "A late answer" })
  app:wait(20)
  assert(app:screen():find("A late answer", 1, true), app:screen())
end)

case("arrows cross deferred pages like j and k", function()
  local keys, arrows = history(pages), history(pages)
  for _, pair in ipairs { { "k", "<Up>" }, { "j", "<Down>" } } do
    press(keys, pair[1]:rep(70))
    press(arrows, pair[2]:rep(70))
    assert(at(keys) == at(arrows), at(arrows) .. " instead of " .. at(keys))
    assert(keys:screen() == arrows:screen(), arrows:screen())
  end
end)

case("an image is one stop for the arrows", function()
  local function image(app)
    app:submit("Draw a palette")
    app:notify("reply", { session = 1, text = "Before\n\n![Palette](palette.png)\n\nAfter" })
  end
  local keys, arrows = history(image), history(image)
  press(keys, "gg")
  press(arrows, "gg")
  local want, got = trail(keys, "j", 5), trail(arrows, "<Down>", 5)
  assert(want == got, got .. "\nnot " .. want)
end)

local FOLDS = [[
  local lines = {}
  for i = 1, 5 do lines[i] = { id = tostring(i), text = "Intro " .. i } end
  doc:replace {
    { id = "intro", lines = lines },
    { id = "one", folded = true, lines = { { id = "1", text = "One" } } },
    { id = "a", parent = "one", lines = { { id = "1", text = "Needle alpha" }, { id = "2", text = "Tail" } } },
    { id = "two", folded = true, lines = { { id = "1", text = "Two" } } },
    { id = "b", parent = "two", lines = { { id = "1", text = "Needle beta" } } },
    { id = "end", lines = { { id = "1", text = "Last" } } },
  }
  ui.root(function()
    return ui.document { key = "root", buffer = doc, start = "top", search_folds = function()
      return { one = false, two = false }, { a = "one", b = "two" }
    end }
  end)
]]

case("cancelling a search closes the folds that it opened", function()
  local app = report(FOLDS)
  local before, cursor = app:screen(), at(app)
  press(app, "/alpha")
  assert(app:screen():find("Needle alpha", 1, true), app:screen())
  press(app, "<Esc>")
  assert(at(app) == cursor, at(app))
  assert(not app:screen():find("Needle", 1, true), app:screen())
  assert(app:screen() == before, app:screen())
end)

case("editing a search closes the folds of earlier matches", function()
  local app = report(FOLDS)
  press(app, "/Needle b")
  local screen = app:screen()
  assert(screen:find("Needle beta", 1, true) and not screen:find("Needle alpha", 1, true), screen)
  press(app, "<BS>")
  screen = app:screen()
  assert(screen:find("Needle alpha", 1, true) and not screen:find("Needle beta", 1, true), screen)
  press(app, "<CR>")
  assert(at(app) == "a/1/0", at(app))
  assert(app:screen():find("Needle alpha", 1, true), app:screen())
end)

case("a search leaves folds that were open", function()
  local app = report(FOLDS)
  press(app, "5jza")
  assert(app:screen():find("Needle alpha", 1, true), app:screen())
  local before = app:screen()
  press(app, "gg/beta<Esc>")
  local screen = app:screen()
  assert(screen:find("Needle alpha", 1, true) and not screen:find("Needle beta", 1, true), screen .. before)
end)

for keys, want in pairs {
  ["V/alpha<CR>"] = "line|Intro 1\nIntro 2\nIntro 3\nIntro 4\nIntro 5\nOne\nNeedle alpha",
  ["V/Needle<CR>n"] = "line|Intro 1\nIntro 2\nIntro 3\nIntro 4\nIntro 5\nOne\nNeedle alpha\nTail\nTwo\nNeedle beta",
  ["v/alpha<CR>"] = "character|Intro 1\nIntro 2\nIntro 3\nIntro 4\nIntro 5\nOne\nNeedle a",
  ["Gv?beta<CR>"] = "character|beta\nL",
  ["GV?Needle<CR>n"] = "line|Needle alpha\nTail\nTwo\nNeedle beta\nLast",
} do
  case("a selection reaches a match inside a fold with " .. keys, function()
    local app = report(FOLDS)
    press(app, keys)
    app:lua("assert(read().anchor, 'the selection ended')")
    press(app, "y")
    local got = app:lua("local r = naive.registers.get(); print(r.kind .. '|' .. r.text)"):gsub("\n+$", "")
    assert(got == want, got)
  end)
end

local function marked(app)
  local colors = {}
  for _, name in ipairs { "search", "search.current" } do
    colors[app:lua(("=naive.ui.highlight.get(%q).bg"):format(name)):match("#%x+")] = true
  end
  for _, _, _, _, bg in app:cells() do
    if colors[bg] then
      return true
    end
  end
  return false
end

local function focus(app)
  return app:inspect().focused .. " " .. app:lua("local w = naive.windows.current() print(w and w.id)")
end

local function clears(app, query)
  local before = focus(app)
  press(app, "/" .. query .. "<CR>")
  assert(marked(app), "no match\n" .. app:screen())
  press(app, "<Esc>")
  assert(not marked(app), "the matches stay\n" .. app:screen())
  assert(focus(app) == before, focus(app) .. " instead of " .. before)
  return before
end

case("Escape clears the matches in a conversation", function()
  local app = history(function(app)
    app:submit("Find the parser")
    app:notify("reply", { session = 1, text = "The parser is ready" })
  end)
  local before = clears(app, "parser")
  press(app, "n")
  assert(marked(app), "n repeats the search")
  press(app, "<Esc><Esc>")
  assert(not marked(app) and focus(app) == before)
end)

case("Escape clears the matches in the sidebar before it leaves", function()
  local app = naive.headless.new { width = 100, height = 24 }
  app:open("/work/alpha")
  app:submit("Fix the parser")
  app:notify("reply", { session = 1, text = "Ready" })
  app:feed("<Esc><C-k>")
  local transcript = focus(app)
  app:feed("<C-h>")
  local sidebar = clears(app, "parser")
  assert(sidebar ~= transcript)
  press(app, "<Esc>")
  assert(focus(app) == transcript, focus(app) .. " instead of " .. transcript)
end)

case("Escape keeps the focus in a window of its own", function()
  local app = report([[
    doc:replace { { id = "text", lines = { { id = "1", text = "A parser" }, { id = "2", text = "More" } } } }
    naive.windows.open(doc, { split = "right" })
  ]])
  app:wait(20)
  assert(app:screen():find("A parser", 1, true), app:screen())
  local before = clears(app, "parser")
  press(app, "<Esc>")
  assert(focus(app) == before, focus(app) .. " instead of " .. before)
end)

case("an outer drag respects the combined minimum of a nested split", function()
  local app = report([[
    local function pane(key)
      return ui.scroll { key = key, text = key }
    end
    ui.root(function()
      return ui.split { key = "outer", size = 30, min_second = 21, pane("files"),
        ui.split { key = "inner", min_first = 8, min_second = 12, pane("source"), pane("log") } }
    end)
  ]])
  app:drag(30, 2, 59, 2)
  local widths = {}
  for _, pane in ipairs(app:inspect().windows) do widths[pane.key] = pane.bounds[3] end
  assert(widths.files == 38 and widths.source == 8 and widths.log == 12, app:screen())
end)

case("only exposed dividers can be dragged through layered splits", function()
  local app = report([[
    local function pane(key)
      return ui.scroll { key = key, text = key }
    end
    ui.root(function()
      return ui.overlay {
        ui.split { key = "base", sizing = "cells", size = 0.5, pane("files"), pane("source") },
        ui.split { key = "front", sizing = "ratio", size = 12, pane("log"), pane("detail") },
      }
    end)
  ]])
  local function check(files, log)
    local widths = {}
    for _, pane in ipairs(app:inspect().windows) do widths[pane.key] = pane.bounds[3] end
    assert(widths.files == files and widths.log == log, app:screen())
  end
  check(30, 12)
  app:drag(30, 10, 35, 10)
  check(30, 12)
  app:drag(30, 0, 35, 0)
  check(35, 12)
  app:drag(18, 10, 26, 10)
  check(35, 20)
  app:resize(120, 24)
  check(35, 40)
end)

case("group readers survive hiding, nesting and floating", function()
  local app = report([[
    local rows = {}
    for i = 1, 100 do
      rows[i] = { id = "r"..i, lines = { { id = "line", text = "Row "..i } } }
    end
    rows[1].folded, rows[2].parent = false, "r1"
    doc:replace(rows)
    local owner = naive.resources.create {
      render = function(win)
        return ui.document { key = "body", buffer = doc, start = "top" }
      end,
    }
    opened, closed = 0, 0
    naive.on("window.open", function() opened = opened + 1 end)
    naive.on("window.close", function(event) if event.key == "other" then closed = closed + 1 end end)
    function move(next_layout, key)
      layout, right = next_layout, key
      naive.windows.focus_group(key)
    end
    ui.root(function()
      local a = ui.windows { key = "left", resource = owner }
      local b = ui.windows { key = right, resource = owner }
      if layout == "overlay" then return ui.overlay { a, b } end
      if layout == "nested" then b = ui.split { key = "inner", b, ui.text("Info") } end
      return ui.split { key = "pair", a, b }
    end)
    move("pair", "right")
  ]])
  app:lua([[
    function snapshot(key)
      local win = assert(naive.windows.find { group = key })
      local name = "@window:"..win.id..":body"
      local view = read(name)
      return { id = win.id, state = win.state, key = name, top = view.top.item, cursor = view.cursor.item }
    end
    naive.windows.focus_group("left")
  ]])
  press(app, "30j10k")
  app:lua([[
    left = snapshot("left")
    assert(left.cursor ~= "r1" and left.top ~= "r1")
    naive.windows.focus_group("right")
  ]])
  app:lua([[
    original = snapshot("right")
    assert(ui.document_action(original.key, function(ctx) ctx.reader:fold("r1", true) end))
  ]])
  press(app, "40j10k")
  app:lua([[
    saved = snapshot("right")
    assert(saved.cursor ~= "r1" and saved.top ~= "r1" and saved.state == original.state)
    move("pair", "other")
  ]])
  for _, layout in ipairs { "nested", "overlay", "pair" } do
    app:lua(('move("%s", "right")'):format(layout))
    app:lua([[
      local win = naive.windows.current()
      assert(win.id == saved.id and win.state == saved.state and not win.zoomed)
      assert(win.floating == (layout == "overlay"))
      for group, before in pairs { left = left, right = saved } do
        local now = snapshot(group)
        assert(now.id == before.id and now.state == before.state)
        assert(now.cursor == before.cursor and now.top == before.top, now.cursor.."/"..now.top)
        assert(ui.document_action(now.key, function(ctx) assert(ctx.reader:folded("r1") == (group == "right")) end))
      end
    ]])
  end
  app:lua([[naive.windows.release("other")]])
  app:wait(20)
  app:lua([[
    assert(opened == 0 and closed == 1 and naive.tabs.count() == 1)
    assert(not naive.windows.find { group = "other" })
  ]])
end)

assert(#failures == 0, "\n" .. table.concat(failures, "\n"))
