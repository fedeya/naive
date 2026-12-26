local t = require("test")
local pack = naive.pack

t.it("browses without loading epic and activates it from the picker", function(app)
  app:open("/work")
  local function open()
    app:feed(":")
    app:filter("plugins")
    app:feed("<CR>")
  end
  open()
  assert(app:dialog().rows[1]:find("epic  [off]", 1, true))
  assert(not package.loaded["naive.epic"])
  app:close()
  assert(not pack.list()[1].enabled)
  open()
  app:feed("<CR>")
  assert(not app:dialog())
  assert(pack.list()[1].enabled)
  assert(require("naive.sessions").decorators.epic)
  local tools = {}
  for _, tool in ipairs(naive.tools.list("/work")) do tools[tool.name] = true end
  assert(tools.start_epic and tools.read_epic and tools.update_epic)
  open()
  assert(app:dialog().rows[1]:find("epic  [on]", 1, true))
end)

t.it("recognizes an existing setup without confusing require with activation", function()
  local epic = require("naive.epic")
  assert(not pack.list()[1].enabled)
  epic.setup({ item_chars = 72 })
  assert(pack.list()[1].enabled)
  pack.enable("epic")
  t.eq(72, epic.item_chars)
end)

t.it("registers a local plugin and passes options once", function()
  local calls = {}
  package.preload["my.board"] = function()
    return { setup = function(opts) calls[#calls + 1] = opts and opts.title or "default" end }
  end
  local spec = { module = "my.board", desc = "Shared notes" }
  pack.register("board", spec)
  assert(not pcall(pack.register, "board", spec))
  assert(not pcall(pack.enable, "missing"))
  local items = pack.list()
  t.eq({ "board", "epic" }, { items[1].name, items[2].name })
  items[1].enabled = true
  assert(not package.loaded["my.board"])
  pack.enable("board", { title = "Work" })
  pack.enable("board")
  assert(not pcall(pack.enable, "board", {}))
  t.eq({ "Work" }, calls)
  assert(pack.list()[1].enabled)
end)

t.it("reports a cycle and allows retry after setup fails", function()
  local retry = false
  package.preload.board = function()
    return { setup = function() if not retry then pack.enable("board") end end }
  end
  pack.register("board", { module = "board", desc = "Shared notes" })
  local ok, err = pcall(pack.enable, "board")
  assert(not ok and err:find("recursive plugin activation", 1, true))
  assert(not pack.list()[1].enabled)
  retry = true
  pack.enable("board")
  assert(pack.list()[1].enabled)
end)

t.it("keeps epic tools off if another plugin owns the resource", function()
  local remove = naive.resources.register("epic", { open = function() end })
  assert(not pcall(pack.enable, "epic"))
  assert(not pack.list()[1].enabled)
  for _, tool in ipairs(naive.tools.list("/work")) do assert(tool.name ~= "start_epic") end
  remove()
  pack.enable("epic")
  assert(pack.list()[1].enabled)
end)
