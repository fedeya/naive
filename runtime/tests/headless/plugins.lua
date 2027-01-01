local app = naive.headless.new({ width = 122, height = 28 })
local function shows(text) assert(app:screen():find(text, 1, true), app:screen()) end

app:open("/work")
app:lua([[
  local list = naive.pack.list
  naive.pack.list = function()
    for _, plugin in ipairs(list()) do
      if plugin.module == "naive.epic" then return { plugin } end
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
shows("Configuration  init.lua")
assert(not app:screen():find("╭ Plugins", 1, true), app:screen())
local function column(text)
  for line in app:screen():gmatch("[^\n]+") do
    local at = line:find(text, 1, true)
    if at then return utf8.len(line:sub(1, at - 1)) end
  end
  error(app:screen())
end
assert(column("Start a new epic") == column("Use the current conversation"))
shows('naive.pack.add("naive.epic")')
local focused = app:inspect().focused
app:feed("jj<CR>")
shows("▸ epic")
assert(not app:screen():find("Commands"))
app:feed("<CR>jjy")
assert(app:inspect().clipboard == 'naive.pack.add("naive.epic")')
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
shows("• :epic")
app:scroll(15, 6, "down")
assert(not app:screen():find("▾ epic", 1, true), app:screen())
app:feed("G")
shows('naive.pack.add("naive.epic")')
app:feed("q")
assert(app:inspect().dialog == before.dialog and app:inspect().focused == before.focused)
shows("Keep my draft")
app:resize(80, 24)

app:lua([[
  naive.pack.list = function()
    return {
      { name = "board", module = "naive.board", desc = "Shared notes", readme = "", enabled = false },
      { name = "tasks", module = "naive.tasks", desc = "Local tasks", readme = "# Todo", enabled = false },
    }
  end
]])
app:feed(":plugins<CR>")
shows("▸ board")
shows("▸ tasks")
app:feed("j<CR>jjy")
shows("Todo")
assert(app:inspect().clipboard == 'naive.pack.add("naive.tasks")')
app:feed("gg<CR>")
shows('naive.pack.add("naive.board")')

app:lua([[
  naive.pack.list = function()
    return {
      { name = "sounds", module = "naive.sounds", desc = "Play alerts", readme = "# Sounds", enabled = true },
    }
  end
]])
app:feed("<Esc>:plugins<CR>")
shows('naive.defaults.disable("naive.sounds")')
app:feed("y")
assert(app:inspect().clipboard == 'naive.defaults.disable("naive.sounds")')
