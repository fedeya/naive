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
    local heading, button, divider, list = table.unpack(app:panes(width, 24), 1, 4)
    t.eq({ x = 0, y = 0, width = 27, height = 2 }, heading.bounds)
    t.eq({ x = 27, y = 0, width = 3, height = 2 }, button.bounds)
    t.eq({ x = 0, y = 2, width = 30, height = 1 }, divider.bounds)
    t.eq(" " .. string.rep("─", 28), divider.spans[1].text)
    t.eq({ x = 0, y = 3, width = 30, height = 20 }, list.bounds)
    t.eq("sessions", list.key)
  end
  local compact = app:panes(80, 7)
  t.eq("sessions", compact[3].key)
  t.eq({ x = 0, y = 1, width = 30, height = 5 }, compact[3].bounds)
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

t.it("renders the Lua header with brand, directory truncation and project picker click", function()
  local header = require("naive.components.header")
  local pickers = require("naive.pickers")
  local picked = 0
  local stub_pickers <close> = t.stub(pickers, {
    projects = function() picked = picked + 1 end,
  })
  local panel = nil
  local stub_panels <close> = t.stub(naive.panels, {
    current = function() return panel end,
  })

  local function draw(ctx, width)
    local node = header(ctx)
    t.eq("text", node.kind)
    t.eq(1, node.height)
    local lines = node.text(width, 1)
    t.eq("panel", lines[1].background)
    local out = {}
    for _, span in ipairs(lines[1]) do
      out[#out + 1] = span.text
    end
    return table.concat(out), lines[1]
  end

  local home_text, home_line = draw({ terminals = {} }, 30)
  t.eq("  naive  Home                 ", home_text)
  t.eq("accent", home_line[1].style)
  home_line[1].on_click()
  home_line[#home_line].on_click()
  t.eq(2, picked)

  local short_text, short_line = draw({ session = { cwd = "/very/long/project/directory" }, terminals = {} }, 20)
  t.eq(20, naive.str.width(short_text))
  t.eq("…", short_line[3].text)
  t.eq("muted", short_line[3].style)
  t.eq("/directory", short_line[4].text)

  panel = { title = "Terminal", terminal_id = 7 }
  local term_text = draw({
    session = { cwd = "/session/dir" },
    terminals = { { id = 7, cwd = "/term/cwd" } },
  }, 30)
  assert(term_text:find("/term/cwd", 1, true), term_text)
end)

t.it("seals private host internals off public naive tables", function()
  local tables = {
    naive = naive,
    ui = naive.ui,
    highlight = naive.ui.highlight,
    bridge = naive.bridge,
    hosts = naive.hosts,
    resources = naive.resources,
    buffers = naive.buffers,
    state = naive.state,
    workspace = naive.workspace,
    commands = naive.commands,
  }
  for name, tbl in pairs(tables) do
    for key in pairs(tbl) do
      if type(key) == "string" then
        assert(key:sub(1, 1) ~= "_", name .. "." .. key .. " should not be public")
      end
    end
  end
  t.eq(nil, naive.ui.panel)
  t.eq(nil, naive.sessions.on_finish)
  t.eq(nil, naive.sessions.on_request)
  t.eq(nil, naive.on_restart)
end)
