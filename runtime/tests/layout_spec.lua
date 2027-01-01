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

naive.keymap.set("n", "X", function()
  ui.float {
    width = 24, height = 4,
    view = ui.column {
      ui.text(function()
        local session = naive.sessions.list({ active = true })[1]
        return { session.root }
      end, { height = "content", wrap = true }),
      ui.rule(),
    },
  }
end)

t.it("reads the active session while measuring dialog text", function(app)
  app:open("/work")
  app:feed("X")
  t.eq({ "/work" }, app:dialog(80, 24).preview)
  t.eq({ "/work" }, app:dialog(60, 18).preview)
end)

t.it("reads session summaries in measured and fixed workspace text", function(app)
  app:open("/first")
  app:turn("Question", "sí")
  app:open("/second")
  ui.root(function()
    return ui.column {
      ui.text(function()
        local latest = naive.sessions.list({ id = 1 })[1].latest_turn
        local message = latest.items.message
        assert(not latest.requests and not latest.interruptible and not message.text)
        assert(message.id == "reply-" .. latest.index)
        return { latest.status, tostring(message.bytes) }
      end, { height = "content" }),
      ui.text(function()
        local session = naive.sessions.list({ active = true })[1]
        return { session.latest_turn and session.latest_turn.status or session.root }
      end, { height = 1 }),
      ui.text("below"),
    }
  end)
  local panes = app:panes(40, 8)
  t.eq(2, panes[1].bounds.height)
  t.eq({ "completed", "3" }, panes[1].lines)
  t.eq({ "/second" }, panes[2].lines)
  app:turn("Next", "Done")
  t.eq({ "completed" }, app:panes(40, 8)[2].lines)
end)

t.it("leaves the rows hidden by text offsets to the flexible sibling", function(app)
  ui.root(function()
    return ui.column {
      ui.text({ "one", "two", "three" }, { height = "content", offset = 2 }),
      ui.text("aaaa bbbb cccc", { height = "content", wrap = true, offset = 1 }),
      ui.text("aaaa bbbb cccc", { height = "content", wrap = true, offset = 2, from_end = true }),
      ui.text("hidden", { height = "content", offset = 8 }),
      ui.text("below"),
    }
  end)
  local panes = app:panes(6, 12)
  for i, height in ipairs { 1, 2, 1, 0, 8 } do
    t.eq(height, panes[i].bounds.height)
  end
  t.eq(4, panes[5].bounds.y)
end)

t.it("resolves whole cells and fractions only", function()
  t.eq(0, ui.cells(0, 100))
  t.eq(1, ui.cells(1, 100))
  t.eq(11, ui.cells(0.5, 21))
  assert(not pcall(ui.cells, 1.5, 100))
  assert(not pcall(ui.cells, -0.5, 100))
end)
