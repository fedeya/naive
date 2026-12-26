local t = require("test")
local pack = naive.pack

local function epic_entry()
  for _, entry in ipairs(pack.list()) do
    if entry.name == "epic" then return entry end
  end
  error("missing bundled epic")
end

t.it("browses without loading epic and activates it from the picker", function(app)
  app:open("/work")
  local function open()
    app:feed(":")
    app:filter("plugins")
    app:feed("<CR>")
    app:filter("epic")
  end
  open()
  assert(app:dialog().rows[1]:find("epic  [off]", 1, true))
  t.eq("Coordinate tasks and share notes", epic_entry().desc)
  assert(not package.loaded["naive.epic"])
  app:close()
  assert(not epic_entry().enabled)
  open()
  app:feed("<CR>")
  assert(not app:dialog())
  assert(epic_entry().enabled)
  assert(require("naive.sessions").decorators.epic)
  local tools = {}
  for _, tool in ipairs(naive.tools.list("/work")) do tools[tool.name] = true end
  assert(tools.start_epic and tools.read_epic and tools.update_epic)
  open()
  assert(app:dialog().rows[1]:find("epic  [on]", 1, true))
end)

t.it("recognizes an existing setup without confusing require with activation", function()
  local epic = require("naive.epic")
  assert(not epic_entry().enabled)
  epic.setup({ item_chars = 72 })
  assert(epic_entry().enabled)
  pack.add("epic")
  t.eq(72, epic.item_chars)
end)

t.it("lists optional modules by name and passes options once", function()
  local catalog = require("naive.pack")({ board = "-- Shared notes\n", other = "return {}" })
  local calls = {}
  package.preload["naive.board"] = function()
    return { setup = function(opts) calls[#calls + 1] = opts and opts.title or "default" end }
  end
  assert(not pcall(catalog.add, "missing"))
  local items = catalog.list()
  t.eq({ "board", "other" }, { items[1].name, items[2].name })
  t.eq({ "Shared notes", "" }, { items[1].desc, items[2].desc })
  items[1].enabled = true
  assert(not package.loaded["naive.board"])
  catalog.add("board", { title = "Work" })
  catalog.add("board")
  assert(not pcall(catalog.add, "board", {}))
  t.eq({ "Work" }, calls)
  assert(catalog.list()[1].enabled)
end)

t.it("reports a cycle and allows retry after setup fails", function()
  local catalog = require("naive.pack")({ board = "" })
  local retry = false
  package.preload["naive.board"] = function()
    return { setup = function() if not retry then catalog.add("board") end end }
  end
  local ok, err = pcall(catalog.add, "board")
  assert(not ok and err:find("recursive plugin activation", 1, true))
  assert(not catalog.list()[1].enabled)
  retry = true
  catalog.add("board")
  assert(catalog.list()[1].enabled)
end)

t.it("keeps epic tools off if another plugin owns the resource", function()
  local remove = naive.resources.register("epic", { open = function() end })
  assert(not pcall(pack.add, "epic"))
  assert(not epic_entry().enabled)
  for _, tool in ipairs(naive.tools.list("/work")) do assert(tool.name ~= "start_epic") end
  remove()
  pack.add("epic")
  assert(epic_entry().enabled)
end)
