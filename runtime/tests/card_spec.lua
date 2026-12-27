local t = require("test")

local card, float
naive.keymap.set("n", "X", function()
  naive.ui.float {
    mode = "normal",
    render = function()
      return float
    end,
  }
end)
naive.keymap.set("n", "Z", function()
  naive.ui.float {
    mode = "normal",
    render = function()
      return { width = card.width, height = 6, view = naive.ui.card(card) }
    end,
  }
end)

local function text(line)
  local parts = {}
  for i, span in ipairs(line) do
    parts[i] = span.text
  end
  return table.concat(parts)
end

t.describe("Card", function()
  t.it("gives plugins a titled surface with aligned hints", function(app)
    card = {
      width = 40,
      title = "Jump to",
      status = "2 places",
      hints = { { "Enter", "open" }, { "Ctrl-y", "copy" }, { "q", "close" } },
      naive.ui.text({ "one", "two" }, { on_click = function() end }),
    }
    app:feed("Z")
    local dialog = assert(app:dialog())
    t.eq("Jump to", dialog.title:match("^%s*(.-)%s*$"))
    t.eq({ "one", "two" }, dialog.rows)
    local node = naive.ui.card(card)
    t.eq("none", node.border)
    t.eq(" Enter open  Ctrl-y copy      q close ", text(node.footer))
    t.eq(38, naive.str.width(text(node.footer)))
  end)

  t.it("shortens control keys, then keeps the way out when hints do not fit", function()
    local function footer(width)
      return text(naive.ui.card({
        width = width,
        hints = { { "Enter", "open" }, { "Ctrl-y", "copy" }, { "Esc", "close" } },
        naive.ui.text(""),
      }).footer)
    end
    t.eq(" Enter open  ^y copy  Esc close ", footer(34))
    t.eq(" Enter open  Esc close ", footer(25))
    t.eq(" Esc close ", footer(13))
    t.eq("", footer(8))
  end)

  t.it("pads and insets its contents without moving the labels", function()
    local body = naive.ui.text("body")
    local node = naive.ui.card { width = 20, height = 7, margin = 4, pad = 1, inset = true, title = "Name", body }
    t.eq({ "column", 20, 7, 3 }, { node.kind, node.width, node.height, #node })
    local frame = node[2]
    t.eq("   Name", text(frame.title))
    t.eq({ 3, 3 }, { frame[1][1].width, frame[1][3].width })
    assert(frame[1][2] == body)
  end)

  t.it("separates the labels from the contents and accepts a footer", function()
    local body = naive.ui.text("body")
    local footer = { naive.ui.span("Esc", "muted") }
    local node = naive.ui.card { width = 20, height = 9, gap = 1, footer = footer, body }
    t.eq({ 1, 1 }, { node[1][1].height, node[1][3].height })
    assert(node[1][2] == body and node.footer == footer)
  end)

  t.it("sizes a float to its rows and drops the blank ones when space is short", function()
    local spec =
      { rows = 5, width = 40, title = "Name", dim = false, background = "code", naive.ui.text("body"), scroll = true }
    local view = naive.ui.card.float({ width = 100, height = 40 }, spec)
    t.eq({ 40, 11, 5, false, "code" }, { view.width, view.height, view.rows, view.dim, view.background })
    view = naive.ui.card.float({ width = 30, height = 9 }, spec)
    t.eq({ 30, 7, 5 }, { view.width, view.height, view.rows })
    spec.rows = 13
    view = naive.ui.card.float({ width = 60, height = 17 }, spec)
    t.eq({ 15, 13 }, { view.height, view.rows })
    spec.rows = 50
    view = naive.ui.card.float({ width = 100, height = 20 }, spec)
    t.eq({ 20, 14 }, { view.height, view.rows })
    view = naive.ui.card.float({ width = 100, height = 10 }, spec)
    t.eq({ 10, 8 }, { view.height, view.rows })
  end)

  t.it("draws the default border of every card unless one overrides it", function()
    local ui = naive.ui
    t.eq("none", ui.card.border)
    t.eq("none", ui.card({ width = 20, ui.text("") }).border)
    ui.card.border = "rounded"
    t.eq("rounded", ui.card({ width = 20, ui.text("") }).border)
    t.eq("double", ui.card({ width = 20, border = "double", ui.text("") }).border)
    local spec = { rows = 1, width = 30, ui.text("") }
    t.eq("rounded", ui.card.float({ width = 80, height = 24 }, spec).view.border)
    spec.border = "single"
    t.eq("single", ui.card.float({ width = 80, height = 24 }, spec).view.border)
    ui.card.border = "none"
  end)

  t.it("rejects surfaces and borders of the wrong type or name", function(app)
    local named = setmetatable({}, {
      __tostring = function()
        return "rounded"
      end,
    })
    local names = '"none", "single", "rounded" or "double"'
    local function fails(view, reason)
      float = view
      app:feed("X")
      local ok, err = pcall(app.dialog, app)
      float = nil
      assert(not ok and tostring(err):find(reason, 1, true), err)
    end
    local function view(spec)
      spec.width, spec.height, spec.view = 20, 6, spec.view or naive.ui.text("")
      return spec
    end
    ---@param border any
    ---@param reason string
    local function rejects(border, reason)
      fails(view { view = naive.ui.frame { border = border, naive.ui.text("") } }, reason)
      fails(view { view = naive.ui.card { width = 20, border = border, naive.ui.text("") } }, reason)
    end
    for _, border in ipairs { false, true, 1, named } do
      rejects(border, "Frame border must be " .. names .. ", got ")
    end
    rejects("thick", "Unknown frame border: thick. Use " .. names)
    for _, dim in ipairs { "false", 0, {} } do
      fails(view { dim = dim }, "Float dim must be a boolean")
    end
    for _, background in ipairs { false, 1, named } do
      fails(view { background = background }, "Float background must be a highlight group")
    end
  end)

  t.it("lets a dialog be one row tall unless it has a frame", function(app)
    local ui = naive.ui
    float = { width = 20, height = 1, view = ui.text("") }
    app:feed("X")
    local function height(view, rows)
      float = { width = 20, height = rows, view = view }
      return assert(app:dialog(80, 24)).height
    end
    local line = ui.row { ui.text(" / ", { width = 3 }), ui.field {} }
    t.eq({ 1, 1, 2 }, { height(line, 0), height(line, 1), height(line, 2) })
    t.eq(3, height(ui.frame { ui.text("") }, 1))
    t.eq(3, height(ui.column { ui.row { ui.card { width = 20, ui.text("") } } }, 1))
    t.eq(5, height(ui.frame { ui.text("") }, 5))
  end)

  t.it("only spaces overflowing contents that can scroll", function()
    local spec = { rows = 20, width = 52, naive.ui.text("") }
    t.eq(16, naive.ui.card.float({ width = 60, height = 18 }, spec).rows)
    spec.scroll = true
    t.eq(12, naive.ui.card.float({ width = 60, height = 18 }, spec).rows)
  end)
end)
