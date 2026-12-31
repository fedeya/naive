local t = require("test")
local pack = naive.pack

local function epic_entry()
  for _, entry in ipairs(pack.list()) do
    if entry.name == "epic" then return entry end
  end
  error("missing bundled epic")
end

t.it("includes bundled documentation without loading the plugin", function()
  local epic = epic_entry()
  t.eq("naive.epic", epic.module)
  t.eq("Coordinate tasks and share notes", epic.desc)
  assert(epic.readme:find("# Epic", 1, true))
  assert(not package.loaded["naive.epic"])
  assert(not epic.enabled)
end)

t.it("recognizes an existing setup without confusing require with activation", function()
  local epic = require("naive.epic")
  assert(not epic_entry().enabled)
  epic.setup({ item_chars = 72 })
  assert(epic_entry().enabled)
  pack.add("naive.epic")
  t.eq(72, epic.item_chars)
end)

t.it("lists optional modules by name and passes options once", function()
  local catalog = require("naive.pack")({
    board = { line = "-- Shared notes\n", readme = "# Board" },
    other = { line = "return {}", readme = "" },
  })
  local calls = {}
  package.preload["naive.board"] = function()
    return { setup = function(opts) calls[#calls + 1] = opts and opts.title or "default" end }
  end
  assert(not pcall(catalog.add, "naive.missing"))
  assert(not pcall(catalog.add, "board"))
  local items = catalog.list()
  t.eq({ "board", "other" }, { items[1].name, items[2].name })
  t.eq({ "Shared notes", "" }, { items[1].desc, items[2].desc })
  items[1].enabled = true
  assert(not package.loaded["naive.board"])
  catalog.add(items[1].module, { title = "Work" })
  catalog.add("naive.board")
  assert(not pcall(catalog.add, "naive.board", {}))
  t.eq({ "Work" }, calls)
  assert(catalog.list()[1].enabled)
end)

t.it("reports a cycle and allows retry after setup fails", function()
  local catalog = require("naive.pack")({ board = { line = "", readme = "" } })
  local retry = false
  package.preload["naive.board"] = function()
    return { setup = function() if not retry then catalog.add("naive.board") end end }
  end
  local ok, err = pcall(catalog.add, "naive.board")
  assert(not ok and err:find("recursive plugin activation", 1, true))
  assert(not catalog.list()[1].enabled)
  retry = true
  catalog.add("naive.board")
  assert(catalog.list()[1].enabled)
end)

t.it("keeps epic tools off if another plugin owns the resource", function()
  local remove = naive.resources.register("epic", { open = function() end })
  assert(not pcall(pack.add, "naive.epic"))
  assert(not epic_entry().enabled)
  for _, tool in ipairs(naive.tools.list("/work")) do assert(tool.name ~= "start_epic") end
  remove()
  pack.add("naive.epic")
  assert(epic_entry().enabled)
end)

t.it("sets up both halves of a split package, and only repeats the one that failed", function()
  local catalog = require("naive.pack")({ board = { line = "", readme = "" } })
  local calls, fail = {}, true
  for _, side in ipairs({ "daemon", "client" }) do
    package.preload["naive.board." .. side] = function()
      return { setup = function(opts)
        calls[#calls + 1] = side .. opts.n
        if side == "daemon" and fail then error("no disk") end
      end }
    end
  end
  assert(not pcall(catalog.add, "naive.board", { n = 1 }))
  assert(not catalog.list()[1].enabled)
  fail = false
  catalog.add("naive.board", { n = 2 })
  t.eq({ "client1", "daemon1", "daemon2" }, calls)
  assert(catalog.list()[1].enabled)
end)

t.it("adds packages outside of the catalog without listing them", function()
  local calls = {}
  package.preload["my-plugin"] = function()
    return { daemon = function() calls[#calls + 1] = "daemon" end, client = function() calls[#calls + 1] = "client" end }
  end
  pack.add("my-plugin")
  pack.add("my-plugin")
  t.eq({ "client", "daemon" }, calls)
  for _, entry in ipairs(pack.list()) do assert(entry.name ~= "my-plugin") end
end)

t.it("adds the epic context placement only while the plugin and fallback are enabled", function()
  local display = require("naive.display")
  local request = { uri = "epic://demo", kind = "epic" }
  t.eq(nil, display.route(request))
  pack.add("naive.epic")
  t.eq({ group = "context", direction = "right", min_width = 32 }, display.route(request))
  request.split = "down"
  t.eq(nil, display.route(request))
  request.split = nil
  naive.display.remove_context()
  t.eq(nil, display.route(request))
end)
