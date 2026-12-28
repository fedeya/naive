local t = require("test")

local function command(app, name)
  app:feed(":")
  app:filter(name)
  app:feed("<CR>")
end

local function lua(app, code)
  app:feed(":")
  app:filter("lua " .. code)
  app:feed("<CR>")
end

local function flush(app)
  for _ = 1, 12 do
    app:timers()
  end
end

t.describe("Quickfix", function()
  t.it("sends filtered picker matches to quickfix with Ctrl-q and steps with ]q / [q / [Q / ]Q", function(app)
    t.one_project()
    app:restore { { title = "Alpha build" }, { title = "Beta test" }, { title = "Alpha review" } }
    t.eq(3, app:current().id)

    command(app, "sessions")
    app:filter("Alpha")
    local picker = app:dialog()
    assert(picker, "expected sessions picker")
    t.eq(4, #picker.rows)

    app:feed("<C-q>")
    local qf = app:dialog()
    assert(qf, "expected :copen drawer after Ctrl-q")
    local joined = table.concat(qf.rows, "\n")
    assert(joined:find("Alpha review", 1, true), joined)
    assert(joined:find("Alpha build", 1, true), joined)
    assert(not joined:find("Beta test", 1, true), joined)

    app:feed("<C-c>")
    t.eq(nil, app:dialog())

    app:feed("]q")
    flush(app)
    t.eq(3, app:current().id)
    assert(app:notice():find("(1/2)", 1, true), app:notice())

    app:feed("]q")
    flush(app)
    t.eq(1, app:current().id)
    assert(app:notice():find("(2/2)", 1, true), app:notice())

    app:feed("]q")
    t.eq("At last quickfix item", app:notice())

    app:feed("[q")
    flush(app)
    t.eq(3, app:current().id)
    assert(app:notice():find("(1/2)", 1, true), app:notice())

    app:feed("[q")
    t.eq("At first quickfix item", app:notice())

    app:feed("]Q")
    flush(app)
    t.eq(1, app:current().id)
    app:feed("[Q")
    flush(app)
    t.eq(3, app:current().id)
  end)

  t.it("records jumplist origins when jumping through quickfix items", function(app)
    t.one_project()
    app:restore { { title = "Alpha" }, { title = "Beta" }, { title = "Gamma" } }
    t.eq(3, app:current().id)

    lua(
      app,
      [[
      local qf = require("naive.quickfix")
      local all = naive.sessions.list()
      qf.set({
        { session = all[1].id, uuid = all[1].uuid },
        { session = all[2].id, uuid = all[2].uuid },
      }, { title = "Targets" })
      ]]
    )

    app:feed("]q")
    flush(app)
    t.eq(1, app:current().id)

    app:feed("<C-o>")
    flush(app)
    t.eq(3, app:current().id)
  end)

  t.it("maintains a history stack with :colder, :cnewer, :cc, drop and :cclear", function(app)
    t.one_project()
    app:restore { { title = "One" }, { title = "Two" }, { title = "Three" } }

    lua(
      app,
      [[
      local qf = require("naive.quickfix")
      local all = naive.sessions.list()
      qf.set({ { session = all[1].id, uuid = all[1].uuid } }, { title = "First list" })
      qf.set({
        { session = all[2].id, uuid = all[2].uuid },
        { session = all[3].id, uuid = all[3].uuid },
      }, { title = "Second list" })
      ]]
    )

    command(app, "cc 2")
    flush(app)
    t.eq(3, app:current().id)

    command(app, "colder")
    assert(app:notice():find("First list", 1, true), app:notice())
    app:feed("]q")
    flush(app)
    t.eq(1, app:current().id)

    command(app, "cnewer")
    assert(app:notice():find("Second list", 1, true), app:notice())

    command(app, "copen")
    local drawer = app:dialog()
    assert(drawer, "expected quickfix drawer")
    app:feed("<C-x>")
    local after_drop = app:dialog()
    assert(after_drop, "expected refreshed quickfix drawer after dropping one item")
    t.eq(1, #after_drop.rows)
    app:feed("<C-c>")

    command(app, "cclear")
    command(app, "copen")
    t.eq(nil, app:dialog())
    t.eq("Quickfix is empty", app:notice())
  end)

  t.it("runs :cdo over valid items and skips deleted sessions", function(app)
    t.one_project()
    app:restore { { title = "One" }, { title = "Two" }, { title = "Three" } }

    lua(
      app,
      [[
      local qf = require("naive.quickfix")
      local all = naive.sessions.list()
      qf.set({
        { session = all[1].id, uuid = all[1].uuid },
        { session = all[2].id, uuid = all[2].uuid },
        { session = all[3].id, uuid = all[3].uuid },
      }, { title = "Batch" })
      naive.sessions.delete(all[2].id)
      ]]
    )

    command(app, 'cdo naive.sessions.set_stage(session.id, "settled")')
    t.eq("Ran on 2 items", app:notice())

    _G._qf_stages = {}
    lua(
      app,
      [[
      for _, s in ipairs(naive.sessions.list()) do
        _G._qf_stages[s.id] = s.stage
      end
      ]]
    )
    local stages = _G._qf_stages
    _G._qf_stages = nil
    t.eq("settled", stages[1])
    t.eq(nil, stages[2])
    t.eq("settled", stages[3])
  end)

  t.it("supports replace, append and quickfix.changed events for plugins", function(app)
    app:open("/a")
    _G._qf_events = 0
    lua(
      app,
      [[
      local qf = require("naive.quickfix")
      naive.on("quickfix.changed", function() _G._qf_events = _G._qf_events + 1 end)
      qf.set({ { label = "A", uri = "custom://a", focus = function() return true end } }, { title = "Custom" })
      qf.set({ { label = "B", uri = "custom://b", focus = function() return true end } }, { action = "append" })
      local list = qf.get()
      _G._qf_count = #list.items
      qf.set({ { label = "C", uri = "custom://c", focus = function() return true end } }, { action = "replace", title = "Replaced" })
      _G._qf_replaced = qf.get().title .. ":" .. #qf.get().items
      ]]
    )
    flush(app)
    local count, replaced, events = _G._qf_count, _G._qf_replaced, _G._qf_events
    _G._qf_count, _G._qf_replaced, _G._qf_events = nil, nil, nil
    t.eq(2, count)
    t.eq("Replaced:1", replaced)
    assert(events >= 3, tostring(events))
  end)
end)
