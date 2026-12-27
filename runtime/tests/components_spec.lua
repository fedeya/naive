local t = require("test")
local ui = require("naive.ui")
local defaults = require("naive.defaults")

naive.g.mapleader = ","
local action = function() end
naive.keymap.set("n", "<leader>r", action)
naive.keymap.del("n", "<leader>n", { default = true })
naive.keymap.del("n", "<prefix>n", { default = true })

t.it("keeps the sidebar at 30 cells across terminal sizes", function(app)
  app:open("/work")
  for _, width in ipairs { 80, 100, 200 } do
    local heading, button, list = table.unpack(app:panes(width, 24), 1, 3)
    t.eq({ x = 0, y = 0, width = 27, height = 1 }, heading.bounds)
    t.eq({ x = 27, y = 0, width = 3, height = 1 }, button.bounds)
    t.eq({ x = 0, y = 1, width = 30, height = 22 }, list.bounds)
    t.eq("sessions", list.key)
  end
end)

t.it("allows hiding and replacing default components", function(app)
  assert(ui == naive.ui and ui.sidebar == nil and ui.workspace == nil)
  defaults.setup {
    header = false, statusline = false, sidebar = false, composer = false,
    transcript = function(ctx)
      t.eq(nil, ctx.new_session_hint)
      return ui.text("No session required")
    end,
  }
  for _, width in ipairs { 60, 120 } do
    local panes = app:panes(width, 18)
    t.eq(1, #panes)
    t.eq({ x = 0, y = 0, width = width, height = 18 }, panes[1].bounds)
    assert(panes[1].focused)
    t.eq({ "No session required" }, panes[1].lines)
    app:open("/work")
  end
end)

t.it("reuses components with remapped action hints", function(app)
  local transcript = require("naive.components.transcript")
  local composer = require("naive.components.composer")
  ui.root(function(ctx)
    t.eq(",r", naive.keymap.hint(action))
    t.eq(nil, naive.keymap.hint(require("naive.pickers").new_session))
    return ui.column { composer(ctx), transcript(ctx) }
  end)
  app:open("/app")
  local panes = app:panes(90, 18)
  t.eq(nil, app:notice())
  assert(panes[1].prompt and panes[2].transcript)
end)

t.it("grows the modal composer at its actual width and caps visible rows", function(app)
  app:open("/work")
  local function height(text, width)
    app:draft(text)
    for _, pane in ipairs(app:panes(width, 24)) do
      if pane.prompt then
        assert(pane.vim)
        return pane.bounds.height - pane.margin_top
      end
    end
    error("missing composer")
  end
  t.eq(3, height("", 100))
  t.eq(5, height("a\nb\n", 100))
  t.eq(4, height(("🍊"):rep(34), 100))
  t.eq(3, height(("🍊"):rep(34), 120))
  t.eq(7, height(("x\n"):rep(25), 120))
end)

t.it("lets plugins nest a vertical workspace split outside a window group", function(app)
  local transcript = require("naive.components.transcript")
  ui.root(function(ctx)
    return ui.split {
      key = "files", size = 20,
      ui.text("Files"),
      ui.split {
        key = "results", direction = "down", size = 0.5,
        transcript(ctx), ui.text("Search results"),
      },
    }
  end)
  app:open("/work")
  local panes = app:panes(100, 24)
  t.eq(nil, app:notice())
  t.eq({ x = 0, y = 0, width = 20, height = 24 }, panes[1].bounds)
  t.eq({ x = 21, y = 0, width = 79, height = 12 }, panes[2].bounds)
  t.eq({ x = 21, y = 13, width = 79, height = 11 }, panes[3].bounds)
end)
