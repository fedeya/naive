local t = require("test")
local map = naive.keymap.set

local items, options
map("n", "P", function()
  naive.ui.select(items, options or {}, function(item)
    naive.notify("chose " .. tostring(item))
  end)
end)

local function label(row)
  return (row:gsub("^▌", ""):match("^%s*(.-)%s*$"))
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

  t.it("scales with the screen without stretching short lists", function(app)
    items = {}
    for i = 1, 60 do items[i] = tostring(i) end
    app:feed("P")
    local wide = app:dialog(200, 60)
    t.eq({ 168, 36, 16, 12 }, { wide.width, wide.height, wide.x, wide.y })
    local narrow = app:dialog(80, 30)
    t.eq({ 67, 18 }, { narrow.width, narrow.height })
    app:feed("<C-c>")
    items = { "one" }
    app:feed("P")
    t.eq(5, app:dialog(200, 60).height)
  end)

  t.it("resizes a fractional picker and measures its preview inside the dialog", function(app)
    local layout = { width = 0.8, height = 0.5, preview = "right", preview_size = 0.25 }
    require("naive.ui.picker").layout = function() return layout end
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

  t.it("supports custom keys, layout and preview", function(app)
    local picker = require("naive.ui.picker")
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

local split_item, split_direction
map("n", "Z", function()
  split_item, split_direction = naive.ui.select({ "first", "second" }, {
    split = true, keys = { i = { ["<C-y>"] = "split_right" } },
  })
end)

t.it("returns the chosen item and split direction to a waiting plugin", function(app)
  app:feed("Z")
  app:filter("sec")
  app:feed("<C-y>")
  t.eq("second", split_item)
  t.eq("right", split_direction)
  app:feed("Z")
  app:filter("", "n")
  app:feed("<C-s>")
  t.eq("first", split_item)
  t.eq("down", split_direction)
  app:feed("Z")
  app:feed("<CR>")
  t.eq("first", split_item)
  t.eq(nil, split_direction)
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
