local app = naive.headless.new({ width = 122, height = 28 })
local function shows(text) assert(app:screen():find(text, 1, true), app:screen()) end

-- Keep the fixture independent of new bundled plugins and their sort order.
app:open("/work")
app:lua([[
  local list = naive.pack.list
  naive.pack.list = function()
    for _, plugin in ipairs(list()) do
      if plugin.name == "epic" then return { plugin } end
    end
    error("missing epic")
  end
]])
app:feed("iKeep my draft<Esc>")
local before = app:inspect()
local windows = app:lua("=#naive.windows.list()")
app:feed(":plugins<CR>")
assert(app:inspect().dialog == "" and app:lua("=#naive.windows.list()") == windows)
shows("○ Inactive")
shows("Coordinate work across sessions")
shows('naive.pack.add("epic")')
local focused = app:inspect().focused
app:feed("jj<CR>")
shows("▸ epic")
assert(not app:screen():find("Commands"))
app:feed("<CR>jjy")
assert(app:inspect().clipboard == 'naive.pack.add("epic")')
app:lua("assert(not package.loaded['naive.epic'])")
app:feed("e")
shows("● Active")
shows("1 active")
assert(app:inspect().focused == focused)
app:lua([[
  assert(require("naive.sessions").decorators.epic)
  local tools = {}
  for _, tool in ipairs(naive.tools.list("/work")) do tools[tool.name] = true end
  assert(tools.start_epic and tools.read_epic and tools.update_epic)
]])
app:feed("<Esc>")
assert(app:inspect().dialog == before.dialog and app:inspect().focused == before.focused)
shows("Keep my draft")
app:feed(":plugins<CR>")
shows("● Active")
app:resize(40, 16)
shows("q close")
app:scroll(15, 6, "down")
assert(not app:screen():find("▾ epic", 1, true), app:screen())
app:feed("G")
shows('naive.pack.add("epic")')
app:feed("q")
assert(app:inspect().dialog == before.dialog and app:inspect().focused == before.focused)
shows("Keep my draft")
app:resize(80, 24)

-- Two collapsed entries, including one without a README.
app:lua([[
  naive.pack.list = function()
    return {
      { name = "board", desc = "Shared notes", readme = "", enabled = false },
      { name = "tasks", desc = "Local tasks", readme = "# Todo", enabled = false },
    }
  end
]])
app:feed(":plugins<CR>")
shows("▸ board")
shows("▸ tasks")
app:feed("j<CR>jjy")
shows("Todo")
assert(app:inspect().clipboard == 'naive.pack.add("tasks")')
app:feed("gg<CR>")
shows('naive.pack.add("board")')
