local failures = {}
local function case(name, run)
  local ok, err = pcall(run)
  if not ok then
    failures[#failures + 1] = name .. ": " .. tostring(err)
  end
end

--- Where a text starts on the screen.
local function find(app, text)
  local y = 0
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    local at = line:find(text, 1, true)
    if at then
      return utf8.len(line:sub(1, at - 1)), y
    end
    y = y + 1
  end
  error("missing " .. text .. "\n" .. app:screen())
end

local function client(size)
  local app = naive.headless.new(size)
  app:lua([[
    naive.g.hide_sidebar = true
    function read()
      return naive.ui.document_state("@window:" .. naive.windows.current().id .. ":naive.history")
    end
  ]])
  return app
end

local function delegated()
  local app = client { width = 100, height = 30 }
  app:open("/work/project")
  app:submit("Delegate the review")
  app:lua([[
    naive.sessions.create({ parent = 1, background = true, prompt = "Read the parser", title = "Review parser",
      links = { ["naive:subagent"] = "spawn" } })
  ]])
  local child = app:lua("return naive.sessions.list()[2].uuid"):match('"(.-)"')
  app:notify("task", { session = 1, id = child, text = "Review parser" })
  app:notify("reply", { session = 1, text = "Everything was delegated" })
  app:feed("<Esc><C-k>")
  return app
end

case("a click opens the subagent under the pointer, wherever the cursor was", function()
  local app = delegated()
  app:feed("gg")
  app:click(find(app, "Agent   Review parser"))
  assert(app:inspect().session == 2, app:screen())
end)

case("a click on another row ignores the subagent that has the cursor", function()
  local app = delegated()
  app:feed("gg")
  for _ = 1, 20 do
    if app:lua("=naive.windows.current().anchor_item") == "1" then
      break
    end
    app:feed("j")
  end
  assert(app:lua("=naive.windows.current().anchor_item") == "1", app:screen())
  app:click(find(app, "Everything was delegated"))
  assert(app:inspect().session == 1, "the reply is not a subagent\n" .. app:screen())
end)

case("a click on the gap above a subagent only moves the cursor", function()
  local app = delegated()
  app:feed("G")
  local x, y = find(app, "Agent   Review parser")
  local n = 0
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    assert(n ~= y - 1 or not line:find("%S"), "expected a gap\n" .. app:screen())
    n = n + 1
  end
  app:click(x, y - 1)
  app:wait(20)
  assert(app:inspect().session == 1, "the gap opened the subagent\n" .. app:screen())
  assert(app:lua("=naive.windows.current().anchor_item") == "1", app:screen())
  app:click(x, y)
  assert(app:inspect().session == 2, app:screen())
end)

case("a click in the other split opens a subagent in that split", function()
  local app = delegated()
  app:lua("naive.sessions.create({ cwd = '/work/other' })")
  app:submit("Unrelated work")
  app:lua([[
    second = naive.windows.current().id
    naive.windows.open(naive.sessions.list({ id = 1 })[1].conversation, { split = "right" })
  ]])
  app:feed("<Esc>")
  app:lua("naive.windows.focus(second)")
  assert(app:inspect().session == 3, app:screen())
  app:click(find(app, "Agent   Review parser"))
  app:wait(20)
  assert(app:inspect().session == 2, app:screen())
  app:lua([[
    assert(naive.windows.get(second).resource == naive.sessions.list({ id = 3 })[1].conversation, "the first split stays")
  ]])
end)

local function pair()
  local app = client { width = 120, height = 30 }
  app:open("/work/one")
  app:submit("First")
  app:notify("reply", { session = 1, text = "Read src/one.rs:1" })
  app:lua("naive.sessions.create({ cwd = '/work/two' })")
  app:submit("Second")
  app:notify("image", {
    session = 2,
    name = "palette.png",
    base64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAIAAAAW4yFwAAAADUlEQVR4nGP4zwAC/wEIAAH/2ZC7NQAAAABJRU5ErkJggg==",
  })
  app:notify("reply", { session = 2, text = "Read src/two.rs:2" })
  app:lua([[
    second = naive.windows.current().id
    naive.windows.open(naive.sessions.list({ id = 1 })[1].conversation, { split = "right" })
    require("naive.links").register(function(link)
      opened, session, project = link, naive.windows.session(), naive.projects.current()
      return true
    end)
  ]])
  app:feed("<Esc>")
  assert(app:inspect().session == 1, app:screen())
  return app
end

case("a link in the other split opens in its own session", function()
  local app = pair()
  app:click(find(app, "src/two.rs"))
  app:wait(20)
  app:lua([[
    assert(opened == "./src/two.rs", tostring(opened))
    assert(session == 2 and project == "/work/two", session .. " " .. tostring(project))
    assert(naive.windows.session() == 2 and naive.windows.current().id == second)
  ]])
  app:click(find(app, "src/one.rs"))
  app:wait(20)
  app:lua([[assert(opened == "./src/one.rs" and session == 1 and project == "/work/one", tostring(project))]])
end)

case("an image in the other split opens from its own session", function()
  local app = pair()
  app:lua([[
    notices = {}
    naive.notify = function(text) notices[#notices + 1] = text end
    require("naive.images").show = function(images) shown = { #images, naive.windows.session() } end
  ]])
  local x, y = find(app, "palette.png")
  app:click(x, y)
  app:feed("<Esc>")
  app:lua("naive.windows.focus(naive.windows.find({ resource = naive.sessions.list({ id = 1 })[1].conversation }).id)")
  app:click(find(app, "▀"))
  app:wait(20)
  app:lua([[assert(shown and shown[1] == 1 and shown[2] == 2, "notices: " .. table.concat(notices, "|"))]])
end)

case("a link in the active window leaves the prompt alone", function()
  local app = pair()
  app:feed("i")
  app:click(find(app, "src/one.rs"))
  app:lua([[assert(opened == "./src/one.rs")]])
  assert(app:inspect().mode == "Insert", app:screen())
end)

local function margins()
  local app = client { width = 60, height = 24 }
  app:open("/work/margins")
  app:submit("Compare the options")
  app:notify("reply", {
    session = 1,
    text = "First line of the answer\n\nSecond line of it\n\n| Name | Size |\n|---|---|\n| one | two |\n\nLast line",
  })
  app:feed("<Esc><C-k>")
  return app
end

local function copied(app, text)
  app:wait(20)
  local got = app:inspect().clipboard
  assert(got == text, ("expected %q, copied %q\n%s"):format(text, tostring(got), app:screen()))
end

case("a drag reaches into both margins", function()
  local app = margins()
  local x, y = find(app, "First line")
  assert(x == 2, x)
  app:drag(x + 9, y, 0, y)
  copied(app, "First line")
  app:drag(x + 6, y, 59, y)
  copied(app, "line of the answer")
end)

case("a drag can start in a margin", function()
  local app = margins()
  local x, y = find(app, "First line")
  app:drag(0, y, x + 4, y)
  copied(app, "First")
  app:drag(1, y, x + 5, select(2, find(app, "Second line")))
  copied(app, "First line of the answer\nSecond")
  app:drag(59, y, x + 18, y)
  copied(app, "answer")
  app:drag(0, select(2, find(app, "Compare the options")), 59, y)
  copied(app, "Compare the options\nFirst line of the answer")
end)

case("a drag from a margin copies a table without its borders", function()
  local app = margins()
  local _, y = find(app, "Name")
  app:drag(0, y, 59, select(2, find(app, "one")))
  copied(app, "Name\tSize\none\ttwo")
end)

case("a drag down a margin copies the rows of a table", function()
  local app = margins()
  local x, first = find(app, "First line")
  local _, name = find(app, "Name")
  local _, one = find(app, "one")
  local _, last = find(app, "Last line")
  local function vertical(column, from, to, text)
    app:drag(x, first, x + 4, first)
    copied(app, "First")
    app:drag(column, from, column, to)
    copied(app, text)
  end
  for _, column in ipairs { 0, 1 } do
    vertical(column, name, one, "Name\tSize\no")
    vertical(column, one, name, "Name\tSize\no")
    vertical(column, name - 1, one + 1, "Name\tSize\none\ttwo")
    vertical(column, name, last, "Name\tSize\none\ttwo\nL")
    vertical(column, name, name + 1, "Name\tSize")
  end
  for _, column in ipairs { 58, 59 } do
    vertical(column, name, one, "e\none\ttwo")
    vertical(column, one, name, "e\none\ttwo")
    vertical(column, name - 1, one + 1, "Name\tSize\none\ttwo")
  end
  vertical(2, name, one, "First")
end)

case("a click on blank padding lands on the nearest text", function()
  local app = margins()
  local first, last = select(2, find(app, "Compare the options")) - 1, select(2, find(app, "Last line"))
  local text, y = {}, 0
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    text[y], y = line, y + 1
  end
  local color = app:lua("=naive.ui.highlight.get('cursorline').bg"):match("#%x+")
  local blank = 0
  for y = first, last do
    blank = blank + (text[y]:find("%S") and 0 or 1)
    app:feed("G")
    app:click(4, y)
    local rows = {}
    for x, row, _, _, bg in app:cells() do
      if x == 40 and bg == color then
        rows[#rows + 1] = row
      end
    end
    local function nearest(row)
      if text[y]:find("%S") then
        return row == y
      end
      local distance = math.abs(row - y)
      for near = y - distance + 1, y + distance - 1 do
        if text[near]:find("%w") then
          return false
        end
      end
      return text[row]:find("%w") ~= nil
    end
    assert(#rows == 1 and nearest(rows[1]), "row " .. y .. " marks " .. table.concat(rows, " ") .. "\n" .. app:screen())
  end
  assert(blank > 5, blank)
end)

case("a click on a blank row picks the closest row of either item", function()
  local app = naive.headless.new { width = 60, height = 24 }
  app:open("/work/report")
  app:feed("<Esc>")
  app:lua([[
    ui = naive.ui
    entered = 0
    resource = naive.resources.create {
      render = function(win) return ui.document { key = "page", buffer = win.primary } end,
    }
    doc = naive.buffers.get_or_create(resource, "report")
    doc:replace {
      { id = "intro", lines = { { id = "1", text = "First" }, { id = "2", text = "Second" } } },
      { id = "card", gap = 2, padding_top = 1, padding_bottom = 2, lines = { { id = "1", text = "Card" } } },
      { id = "grid", gap = 2, markdown_table = "| Name | Size |\n|---|---|\n| one | two |" },
      { id = "end", gap = 1, lines = { { id = "1", text = "Last" } } },
    }
    naive.keymap.set("n", "<CR>", function() entered = entered + 1 end, { buffer = doc, target = "item" })
    ui.root(function()
      return ui.document { key = "root", buffer = doc, start = "top", activate_on_click = true }
    end)
  ]])
  local _, second = find(app, "Second")
  local _, card = find(app, "Card")
  local _, name = find(app, "Name")
  local _, last = find(app, "Last")
  assert(second == 1 and card == 5 and name == 11, app:screen())
  local function lands(y, item, line)
    app:feed("gg")
    app:click(3, y)
    app:wait(20)
    local got = app:lua("local c = ui.document_state('root').cursor; print(c.item .. '/' .. c.line)"):gsub("\n", "")
    assert(got == item .. "/" .. line, ("row %d lands on %s\n%s"):format(y, got, app:screen()))
  end
  lands(second + 1, "intro", "2")
  lands(second + 2, "card", "1")
  lands(second + 3, "card", "1")
  lands(card + 1, "card", "1")
  lands(card + 2, "card", "1")
  lands(card + 3, "grid", "1")
  lands(card + 4, "grid", "1")
  lands(last - 1, "end", "1")
  app:lua("assert(entered == 0, entered)")
  app:click(3, card)
  app:lua("assert(entered == 1, entered)")
end)

assert(#failures == 0, "\n" .. table.concat(failures, "\n"))
