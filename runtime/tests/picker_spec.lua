local t = require("test")
local map = naive.keymap.set

local items, options
map("n", "P", function()
  naive.ui.select(items, options or {}, function(item)
    naive.notify("chose " .. tostring(item))
  end)
end)

local picker = require("naive.ui.picker")

local function use_layout(layout) picker.layout = layout end

local function label(row)
  return row:match("^%s*(.-)%s*$")
end

t.describe("Picker", function()
  t.it("ranks fuzzy matches and accepts words in any order", function(app)
    items = { "my-server", "docs", "src/view.rs", "servo", "Übersicht" }
    app:feed("P")
    local function search(query)
      app:filter(query)
      local rows = app:dialog().rows
      for i, row in ipairs(rows) do rows[i] = label(row) end
      return rows
    end
    t.eq({ "servo", "my-server" }, search("serv"))
    t.eq({ "src/view.rs", "servo", "my-server" }, search("sv"))
    t.eq({ "src/view.rs" }, search("rs view"))
    t.eq({ "Übersicht" }, search("über"))
    t.eq({ "Übersicht" }, search("uber"))
    t.eq({ "Übersicht" }, search("UBER"))
    t.eq({ "No matches." }, search("zzz"))
    app:feed("<CR>")
    assert(app:dialog())
    t.eq(nil, app:notice())
  end)

  t.it("moves through a long list in insert and normal modes", function(app)
    items = {}
    for i = 1, 40 do items[i] = ("item %02d"):format(i) end
    app:feed("P")
    local function at(...)
      for _, key in ipairs { ... } do app:feed(key) end
      local dialog = app:dialog()
      return label(dialog.rows[dialog.selected])
    end
    t.eq("item 03", at("<C-n>", "<C-n>", "<C-p>", "<Down>"))
    app:filter("", "n")
    t.eq("item 04", at("j", "j", "k"))
    t.eq("item 40", at("G", "j"))
    t.eq("item 40", at("<C-u>", "<C-d>"))
    t.eq("item 01", at("gg", "k"))
    app:feed("G")
    app:feed("<CR>")
    t.eq("chose item 40", app:notice())
    t.eq(nil, app:dialog())
  end)

  t.it("caps long lists and keeps the filter in place for short lists", function(app)
    items = {}
    for i = 1, 60 do items[i] = tostring(i) end
    app:feed("P")
    local wide = assert(app:dialog(200, 60))
    t.eq({ 64, 19, 68, 20 }, { wide.width, wide.height, wide.x, wide.y })
    local narrow = app:dialog(60, 14)
    t.eq({ 50, 12 }, { narrow.width, narrow.height })
    app:feed("<C-c>")
    items = { "one" }
    app:feed("P")
    local short = app:dialog(200, 60)
    t.eq({ 64, 8, wide.y }, { short.width, short.height, short.y })
    app:filter("missing")
    local filtered = assert(app:dialog(200, 60))
    t.eq({ short.height, short.y }, { filtered.height, filtered.y })
  end)

  t.it("resizes a fractional picker and measures its preview inside the dialog", function(app)
    local layout = { width = 0.8, height = 0.5, preview = "right", preview_size = 0.25 }
    use_layout(function() return layout end)
    items = {}
    for i = 1, 30 do items[i] = tostring(i) end
    local preview
    options = {
      preview = function(item, size)
        preview = size
        return item
      end,
    }
    app:feed("P")
    local wide = app:dialog(120, 40)
    t.eq({ 96, 20, 12, 10 }, { wide.width, wide.height, wide.x, wide.y })
    t.eq(16, #wide.rows)
    t.eq({ width = 20, height = 18 }, preview)
    layout.preview = "below"
    local narrow = app:dialog(80, 32)
    t.eq({ 64, 16, 8, 8 }, { narrow.width, narrow.height, narrow.x, narrow.y })
    t.eq(8, #narrow.rows)
    t.eq({ width = 60, height = 2 }, preview)
    app:feed("<PageDown>")
    t.eq(5, app:dialog(80, 32).selected)
  end)

  t.it("takes vertical padding from the picker height", function(app)
    local layout = { width = 0.8, height = 20, preview = "right", preview_size = 0.25, pad = 1 }
    use_layout(function() return layout end)
    items = {}
    for i = 1, 30 do items[i] = tostring(i) end
    local preview
    options = { preview = function(item, size)
      preview = size
      return item
    end }
    app:feed("P")
    local side = assert(app:dialog(120, 40))
    t.eq({ 20, 13 }, { side.height, #side.rows })
    t.eq({ width = 20, height = 15 }, preview)
    layout.preview, layout.preview_size = "below", 8
    local below = assert(app:dialog(120, 40))
    t.eq({ 20, 6 }, { below.height, #below.rows })
    t.eq({ width = 92, height = 5 }, preview)
  end)

  local function numbered(count, detail)
    items = {}
    for i = 1, count do items[i] = "item " .. i end
    return function(item) return item, detail end
  end

  local function box(app, columns, rows)
    local dialog = assert(app:dialog(columns, rows))
    return { dialog.x, dialog.y, dialog.width, dialog.height }, dialog
  end

  t.it("fits the select preset to its choices", function(app)
    options = { preset = "select", format_item = numbered(3) }
    app:feed("P")
    t.eq({ 38, 11, 44, 10 }, (box(app, 120, 32)))
    t.eq({ 2, 3, 44, 7 }, (box(app, 48, 14)))
    app:feed("<C-c>")
    options = { preset = "select", format_item = numbered(2, ("detail "):rep(9)) }
    app:feed("P")
    local bounds, stacked = box(app, 120, 32)
    t.eq({ 33, 10, 54, 11 }, bounds)
    t.eq(4, #stacked.rows)
    assert(stacked.rows[2]:find("detail", 1, true))
  end)

  t.it("opens the dropdown preset near the top and keeps it there", function(app)
    options = { preset = "dropdown", format_item = numbered(40) }
    app:feed("P")
    local bounds, long = box(app, 120, 36)
    t.eq({ 25, 6, 70, 21 }, bounds)
    t.eq(14, #long.rows)
    app:filter("item 7")
    t.eq(bounds, (box(app, 120, 36)))
    local small = assert(app:dialog(60, 14))
    assert(small.y + small.height <= 14 and #small.rows > 0)
    app:feed("<C-c>")
    options = { preset = "dropdown", format_item = numbered(2) }
    app:feed("P")
    t.eq({ 25, 6, 70, 9 }, (box(app, 120, 36)))
  end)

  t.it("gives the wide preset a preview beside or below its list", function(app)
    local preview
    options = { preset = "wide", format_item = numbered(40), preview = function(item, size)
      preview = size
      return item
    end }
    app:feed("P")
    local bounds, side = box(app, 160, 44)
    t.eq({ 9, 4, 141, 35 }, bounds)
    assert(side.preview_x > side.x + 50)
    t.eq({ width = 81, height = 30 }, preview)
    local large = assert(app:dialog(260, 80))
    t.eq({ 180, 48 }, { large.width, large.height })
    local below = assert(app:dialog(90, 30))
    t.eq(83, below.width)
    assert(below.preview_y > below.y + #below.rows)
    t.eq(nil, app:dialog(80, 14).preview)
  end)

  t.it("uses the wide preset for expanded pickers without one", function(app)
    options = { expanded = true, format_item = numbered(5, "detail") }
    app:feed("P")
    local bounds, expanded = box(app, 120, 40)
    t.eq({ 5, 4, 110, 32 }, bounds)
    t.eq(10, #expanded.rows)
    app:feed("<C-c>")
    options.preset = "dropdown"
    app:feed("P")
    t.eq(70, assert(app:dialog(120, 40)).width)
  end)

  t.it("anchors ivy above the statusline and corner at the right", function(app)
    options = { preset = "ivy", format_item = numbered(40) }
    app:feed("P")
    t.eq({ 0, 21, 120, 14 }, (box(app, 120, 36)))
    app:feed("<C-c>")
    options = { preset = "corner", format_item = numbered(5) }
    app:feed("P")
    t.eq({ 84, 1, 34, 12 }, (box(app, 120, 36)))
    app:feed("<C-c>")
    options.format_item = numbered(5, "dark")
    app:feed("P")
    assert(app:dialog(120, 36).rows[1]:find("dark", 1, true))
    local small = assert(app:dialog(40, 12))
    assert(small.x >= 0 and small.y + small.height < 12)
  end)

  t.it("never trades results for blank rows when the height is limited", function(app)
    for _, preset in ipairs({ "default", "select", "dropdown", "wide", "ivy", "corner" }) do
      for _, preview in ipairs({ false, true }) do
        for height = 5, 12 do
          items = { "AAA", "BBB" }
          options = {
            preset = preset ~= "default" and preset or nil, max_height = height,
            preview = preview and tostring or nil,
          }
          app:feed("P")
          local dialog = assert(app:dialog(100, 30))
          assert(dialog.height <= height, preset .. " " .. dialog.height)
          t.eq(height == 5 and 1 or 2, #dialog.rows)
          app:feed("<Down>")
          dialog = assert(app:dialog(100, 30))
          t.eq("BBB", label(dialog.rows[dialog.selected]))
          app:feed("<C-c>")
        end
      end
    end
  end)

  t.it("limits ivy like the other presets", function(app)
    options = { preset = "ivy", max_width = 60, max_height = 9, format_item = numbered(40) }
    app:feed("P")
    local bounds, small = box(app, 120, 40)
    t.eq({ 0, 30, 60, 9 }, bounds)
    t.eq(5, #small.rows)
    app:feed("<C-c>")
    options.preview = tostring
    app:feed("P")
    t.eq(nil, app:dialog(120, 40).preview)
    app:feed("<C-c>")
    options.max_width, options.max_height = nil, nil
    app:feed("P")
    assert(app:dialog(120, 40).preview)
  end)

  t.it("shows a dropdown preview below the results when there is room", function(app)
    options = { preset = "dropdown", format_item = numbered(3), preview = function(item) return "about " .. item end }
    app:feed("P")
    local bounds, tall = box(app, 120, 36)
    t.eq({ 25, 6, 70, 17 }, bounds)
    t.eq(3, #tall.rows)
    assert(tall.preview_y > tall.y + 3)
    t.eq("about item 1", tall.preview[1])
    local short = assert(app:dialog(120, 14))
    t.eq(nil, short.preview)
    t.eq(3, #short.rows)
  end)

  t.it("keeps the select width while the match count changes", function(app)
    options = { preset = "select", prompt = ("p"):rep(39), format_item = numbered(10) }
    app:feed("P")
    local all = assert(app:dialog(120, 36))
    app:filter("item 10")
    local one = assert(app:dialog(120, 36))
    t.eq(1, #one.rows)
    t.eq({ all.x, all.width }, { one.x, one.width })
  end)

  t.it("composes presets and lets a layout override all of them", function(app)
    options = { format_item = numbered(5), preset = function(ctx)
      local layout = picker.presets.dropdown(ctx)
      layout.width = 50
      return layout
    end }
    app:feed("P")
    t.eq(50, assert(app:dialog(120, 36)).width)
    app:feed("<C-c>")
    picker.presets.tiny = function() return { width = 30, height = 9 } end
    options.preset = "tiny"
    app:feed("P")
    t.eq({ 45, 13, 30, 9 }, (box(app, 120, 36)))
    local layout = picker.layout
    use_layout(function(ctx)
      ctx.preset = "ivy"
      return layout(ctx)
    end)
    t.eq(120, assert(app:dialog(120, 36)).width)
  end)

  t.it("names an unknown preset in the error", function(app)
    items, options = { "one" }, { preset = "sidewyas" }
    app:feed("P")
    local ok, err = pcall(app.dialog, app, 120, 36)
    assert(not ok and tostring(err):find("Unknown picker preset sidewyas", 1, true), err)
  end)

  t.it("shortens a long prompt instead of dropping it", function(app)
    options = { preset = "select", header = "Delete session", format_item = numbered(2), prompt = ("Fix "):rep(20) }
    app:feed("P")
    local title = assert(app:dialog(120, 36)).title
    assert(title:find("Delete session · Fix", 1, true) and title:find("…", 1, true), title)
  end)

  t.it("measures wrapping only when it can affect preview scrolling", function(app)
    local overflow, calls = picker.overflow, 0
    picker.overflow = function(...)
      calls = calls + 1
      return overflow(...)
    end
    local lines = {}
    for i = 1, 100 do lines[i] = tostring(i) end
    items = { "one" }
    options = { expanded = true, preview = function() return lines end }
    app:feed("P")
    app:dialog(180, 48)
    app:feed("<C-f>")
    app:dialog(180, 48)
    t.eq(0, calls)
    lines = { ("word "):rep(400) }
    app:dialog(180, 48)
    t.eq(1, calls)
  end)

  t.it("supports custom keys, layout and preview", function(app)
    picker.keys.i["<Esc>"] = "close"
    local layout = picker.layout
    picker.layout = function(ctx)
      local bounds = layout(ctx)
      assert(ctx.total == 2 and ctx.preview)
      bounds.y = 2
      return bounds
    end
    items = { "one", "two" }
    options = {
      preview = function(item) return "About " .. item end,
      keys = { i = {
        ["<C-y>"] = function(menu) naive.notify("copied " .. menu:current()) end,
        ["<C-n>"] = false,
      } },
    }
    app:feed("P")
    local wide = app:dialog(120, 30)
    t.eq(2, wide.y)
    local large = assert(app:dialog(200, 60))
    t.eq({ 112, 15 }, { large.width, large.height })
    t.eq("About one", wide.preview[1])
    t.eq("About one", app:dialog(80, 30).preview[1])
    t.eq(nil, app:dialog(80, 12).preview)
    local ok, err = pcall(app.feed, app, "<C-n>")
    assert(not ok and tostring(err):find("unbound dialog key", 1, true))
    app:feed("<C-y>")
    t.eq("copied one", app:notice())
    assert(app:dialog())
    app:feed("<Esc>")
    t.eq("chose nil", app:notice())
  end)
end)

local calls = 0
map("n", "<leader>p", function()
  calls = calls + 1
  local a, b = { id = 1 }, { id = 2 }
  naive.ui.select({ a, b }, {
    prompt = "Review",
    format_item = function(item) return "Issue", "#" .. item.id end,
    filter = function(all, query)
      if query == "reverse" then return { b, a } end
      return all
    end,
  }, function(item)
    if item then assert(item == b) end
    naive.notify(calls .. "/" .. (item and item.id or "cancel"))
  end)
end)

t.it("callbacks retain state and return original items with duplicate labels", function(app)
  app:feed(" p")
  assert(app:dialog().title:find("Review"))
  app:filter("reverse")
  assert(app:dialog().rows[1]:find("#2"))
  app:click(1)
  t.eq("1/2", app:notice())
  t.eq(nil, app:dialog())
  app:feed(" p")
  app:close()
  t.eq("2/cancel", app:notice())
  t.eq(nil, app:dialog())
end)

local choice, copied
map("n", "Z", function()
  choice = "waiting"
  choice = naive.ui.select({ "first", "second" }, {
    actions = {
      { key = "<C-y>", desc = "copy", run = function(item) copied = item end },
    },
  })
end)

t.it("resumes a waiting plugin exactly once after an alternative action", function(app)
  app:feed("Z")
  app:filter("sec")
  t.eq("waiting", choice)
  app:feed("<C-y>")
  t.eq("second", copied)
  t.eq(nil, choice)
  t.eq(nil, app:dialog())
  app:feed("Z")
  app:feed("<CR>")
  t.eq("first", choice)
  t.eq("second", copied)
end)

t.it("uses the selected value for actions and respects per-mode overrides", function(app)
  local first, second = { title = "same" }, { title = "same" }
  local selected
  items = { first, second }
  options = {
    format_item = function(item) return item.title end,
    actions = {
      { key = "<C-n>", desc = "pin", run = function(item) selected = item end },
    },
    keys = { i = { ["<C-n>"] = "next" } },
    keep_open = true,
  }
  app:feed("P")
  app:feed("<C-n>")
  t.eq(2, app:dialog().selected)
  t.eq(nil, selected)
  app:filter("missing", "n")
  app:feed("<C-n>")
  t.eq(nil, selected)
  app:filter("", "n")
  app:feed("j")
  app:feed("<C-n>")
  assert(selected == second)
  t.eq(nil, app:notice())
  assert(app:dialog())
end)

t.it("leaves split keys alone for ordinary selectors", function(app)
  items = { "first" }
  app:feed("P")
  for _, key in ipairs({ "<C-v>", "<C-s>" }) do
    local ok, err = pcall(app.feed, app, key)
    assert(not ok and tostring(err):find("unbound dialog key", 1, true))
  end
  assert(app:dialog())
end)

t.it("history ignores stale results after edits and close and finds the turn by UUID after a new arrival in a shell tab", function()
  local callbacks, timer, filter, choose, visible = {}
  local sessions = {
    { id = 1, uuid = "here", root = "/here", active = true },
    { id = 2, uuid = "there", root = "/there", project = "Other", title = "Plan", loaded_turns = 1, has_older = true },
  }
  naive.sessions.list = t.session_list(sessions)
  naive.defer = function(_, fn) timer = fn end
  naive.cancel_timer = function(fn) if fn == timer then timer = nil end end
  naive.sessions.search = function(text, _, done) callbacks[text] = done end
  naive.ui.select = function(source, opts, done)
    filter, choose = opts.filter, done
    source(function(rows) visible = rows end)
  end
  local hit = { session = 2, uuid = "there", turn_uuid = "match", snippet = "New\ntext", offset = 4 }
  local function search(text)
    t.eq({}, filter(visible, text))
    timer()
    return callbacks[text]
  end
  local open = require("naive.pickers").search
  open()
  local old, new = search("old"), search("new")
  new({ matches = { hit } })
  old({ matches = {} })
  t.eq("Plan · Other", visible[1].label)
  t.eq("New text", visible[1].snippet)
  local late = search("late")
  choose(nil)
  late({ matches = {} })
  t.eq(hit, visible[1])
  open()
  search("text")({ matches = { hit } })
  local jumped
  local shell, chat = {}, {}
  local current = shell
  sessions[2].conversation = chat
  sessions[2].loaded_turns = 2
  naive.windows.current = function() return { resource = current } end
  naive.windows.find = function(opts)
    assert(opts.resource == chat)
    return { id = 17 }
  end
  naive.windows.focus = function(id)
    t.eq(17, id)
    current = chat
  end
  naive.sessions.turns = function(_, opts)
    if sessions[2].loaded_turns == 2 then
      return { { uuid = "latest", index = 1 }, { uuid = "running", index = 2 } }
    end
    t.eq(5, opts.through)
    return { { uuid = "match", index = 2 }, { uuid = "wrong", index = 3 } }
  end
  naive.sessions.focus = function(id)
    t.eq(2, id)
    sessions[1].active, sessions[2].active = false, true
  end
  naive.sessions.load = function(_, done) done() end
  naive.sessions.load_older = function(id, count, done)
    t.eq(2, id)
    t.eq(10, count)
    sessions[2].loaded_turns = 7
    done(true)
  end
  naive.windows.set_turn = function(index) jumped = index end
  choose(visible[1])
  timer()
  assert(current == chat)
  timer()
  timer()
  t.eq(2, jumped)
end)

t.it("reports a missing search result after the last page", function()
  local chat, notice = {}
  local session = { id = 1, uuid = "here", conversation = chat, active = true, loaded_turns = 1, has_older = true }
  naive.sessions.list = t.session_list({ session })
  naive.sessions.focus = function() end
  naive.sessions.load = function(_, done) done() end
  naive.sessions.turns = function() return { { uuid = "other", index = 1 } } end
  naive.sessions.load_older = function(_, _, done)
    t.eq(nil, notice)
    session.loaded_turns, session.has_older = 2, false
    done(true, false)
  end
  naive.windows.current = function() return { resource = chat } end
  naive.windows.set_turn = function() error("unexpected jump") end
  naive.notify = function(text) notice = text end
  naive.defer = function(_, fn) fn() end
  naive.cancel_timer = function() end
  naive.ui.select = function(_, _, choose)
    choose({ session = 1, uuid = "here", turn_uuid = "missing" })
  end
  require("naive.pickers").search()
  t.eq("Could not find the selected turn", notice)
end)

t.it("tunes path scoring when opts.paths is set", function(app)
  items = { "src/composer/helpers/other.lua", "src/composer.lua" }
  options = { paths = true }
  app:feed("P")
  app:filter("cmpsr")
  local rows = app:dialog().rows
  t.eq("src/composer.lua", label(rows[1]))
  t.eq("src/composer/helpers/other.lua", label(rows[2]))
  options = nil
end)
