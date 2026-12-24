local t = require("test")
local tools = naive.tools
require("naive.dev").setup("/work/naive")

t.it("only offers development controls inside the trusted checkout", function(app)
  app:open("/work/other")
  local other = app:current()
  local _, notes = tools.describe(other)
  assert(not notes:find("dev_start"))
  assert(not pcall(tools.call, other, nil, "dev_screen", {}))
  app:open("/work/naive")
  local session = app:current()
  local _, instructions = tools.describe(session)
  assert(instructions:find("dev_start"))
  t.eq(nil, tools.program("dev_lua"))
  t.eq("/work/naive/scripts/preview", tools.program("dev_screen"))
  t.eq({ "click", "--", "4", "8" }, tools.call(session, nil, "dev_click", { x = 4, y = 8 }))
  t.eq({ "type", "--", "--config=bad" }, tools.call(session, nil, "dev_type", { text = "--config=bad" }))
  assert(not pcall(tools.call, session, nil, "dev_click", { x = -1, y = 8 }))
  assert(not pcall(tools.call, session, nil, "dev_screen", { cwd = "/work/other" }))
  assert(not pcall(tools.call, session, nil, "dev_keys", {}))
end)

t.it("opens the preview in a new split", function(app)
  app:open("/work/naive")
  app:panes(140, 30)
  app:feed(":")
  app:filter("dev")
  app:feed("<CR>")
  local panes = app:panes(140, 30)
  for _, pane in ipairs(panes) do
    if pane.focused and not pane.transcript and not pane.prompt then return end
  end
  error("expected the preview split to take focus")
end)

t.it("replays session results and registered actions in order", function()
  local preview = require("naive.preview")
  local events = {}
  local client = {
    open = function(_, path) table.insert(events, path) end,
    submit = function(_, text) table.insert(events, text) end,
    inspect = function() return { session = 1 } end,
    notify = function(_, name, params) table.insert(events, { name, params }) end,
    feed = function(_, keys) table.insert(events, keys) end,
  }
  naive.headless = { new = function(opts)
    t.eq(80, opts.width)
    t.eq(20, opts.height)
    return client
  end }
  preview.register("search", { "query" }, "Search", function(app, args)
    app:feed("/" .. args.query)
  end)
  preview.replay({
    size = "80x20",
    sessions = { { path = "/work/test", prompt = "test", approval = "Proceed?" } },
    steps = { { search = { query = "hello" } } },
  })
  t.eq({ "/work/test", "test", { "approval", { session = 1, text = "Proceed?" } }, "/hello" }, events)
  assert(not pcall(preview.seed, client, { path = "a", prompt = "b", reply = "c", error = "d" }))
end)

t.it("keeps executable commands out of the preview action registry", function()
  local preview = require("naive.preview")
  for _, name in ipairs({ "lua", "run", "replay", "watch", "--plugin" }) do
    assert(not pcall(preview.register, name, {}, "Reserved", function() end))
  end
end)
