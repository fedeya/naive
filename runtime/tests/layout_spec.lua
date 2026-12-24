local t = require("test")
local ui = naive.ui

t.it("sizes nested workspace views relative to their parent", function(app)
  ui.root(function()
    return ui.row {
      ui.text("Left", { width = 0.25 }),
      ui.column {
        ui.text("Top", { height = 0.5, width = 0.5 }),
        ui.text("Bottom"),
      },
    }
  end)
  local panes = app:panes(80, 24)
  t.eq({ x = 20, y = 0, width = 30, height = 12 }, panes[2].bounds)
  t.eq({ x = 20, y = 12, width = 60, height = 12 }, panes[3].bounds)
end)

naive.keymap.set("n", "F", function()
  ui.float {
    render = function()
      return {
        width = 0.5, height = 10,
        view = ui.row { ui.text("Left", { width = 0.25 }), ui.text("Right", { wrap = true }) },
      }
    end,
  }
end)

t.it("mixes screen fractions, fixed rows and nested float fractions", function(app)
  app:feed("F")
  local dialog = app:dialog(96, 30)
  t.eq({ 48, 10, 24, 10 }, { dialog.width, dialog.height, dialog.x, dialog.y })
  t.eq(36, dialog.preview_x)
  t.eq(41, app:dialog(81, 24).width)
end)

t.it("resolves whole cells and fractions only", function()
  t.eq(0, ui.cells(0, 100))
  t.eq(1, ui.cells(1, 100))
  t.eq(11, ui.cells(0.5, 21))
  assert(not pcall(ui.cells, 1.5, 100))
  assert(not pcall(ui.cells, -0.5, 100))
end)
