local t = require("test")

local card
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
    local dialog = app:dialog()
    t.eq("Jump to", dialog.title:match("^%s*(.-)%s*$"))
    t.eq({ "one", "two" }, dialog.rows)
    local node = naive.ui.card(card)
    t.eq(false, node.border)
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
end)
