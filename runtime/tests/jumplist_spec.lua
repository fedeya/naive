local t = require("test")
local jumplist = require("naive.jumplist")
local locations = require("naive.locations")

local function flush(app)
  for _ = 1, 12 do
    app:timers()
  end
end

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

t.describe("Jumplist", function()
  t.it("traverses sessions backward and forward with Ctrl-o and Ctrl-i", function(app)
    t.one_project()
    app:restore { { title = "Alpha" }, { title = "Beta" }, { title = "Gamma" } }
    t.eq(3, app:current().id)

    app:feed("]s")
    flush(app)
    t.eq(2, app:current().id)
    app:feed("]s")
    flush(app)
    t.eq(1, app:current().id)

    app:feed("<C-o>")
    flush(app)
    t.eq(2, app:current().id)
    app:feed("<C-o>")
    flush(app)
    t.eq(3, app:current().id)
    app:feed("<C-o>")
    t.eq(3, app:current().id)
    t.eq("No older jump", app:notice())

    app:feed("<C-i>")
    flush(app)
    t.eq(2, app:current().id)
    app:feed("<C-i>")
    flush(app)
    t.eq(1, app:current().id)
    app:feed("<C-i>")
    t.eq(1, app:current().id)
    t.eq("No newer jump", app:notice())
  end)

  t.it("truncates forward history when branching from an older jump", function(app)
    t.one_project()
    app:restore { { title = "One" }, { title = "Two" }, { title = "Three" }, { title = "Four" } }
    t.eq(4, app:current().id)

    app:feed("]s")
    flush(app)
    t.eq(3, app:current().id)
    app:feed("]s")
    flush(app)
    t.eq(2, app:current().id)

    app:feed("<C-o>")
    flush(app)
    t.eq(3, app:current().id)

    app:feed("[s")
    flush(app)
    t.eq(4, app:current().id)
    app:feed("<C-i>")
    t.eq(4, app:current().id)
    t.eq("No newer jump", app:notice())

    app:feed("<C-o>")
    flush(app)
    t.eq(3, app:current().id)
    app:feed("<C-o>")
    flush(app)
    t.eq(4, app:current().id)
    app:feed("<C-i>")
    flush(app)
    t.eq(3, app:current().id)
    app:feed("<C-i>")
    flush(app)
    t.eq(4, app:current().id)
  end)

  t.it("skips deleted sessions cleanly", function(app)
    t.one_project()
    app:restore { { title = "Alpha" }, { title = "Beta" }, { title = "Gamma" } }
    app:feed("]s")
    flush(app)
    local middle = app:current().id
    app:feed("]s")
    flush(app)
    t.eq(1, app:current().id)

    lua(app, ("naive.sessions.delete(%d)"):format(middle))

    app:feed("<C-o>")
    flush(app)
    t.eq(3, app:current().id)
    app:feed("<C-i>")
    flush(app)
    t.eq(1, app:current().id)
  end)

  t.it("opens the :jumps picker and clears with :clearjumps", function(app)
    t.one_project()
    app:restore { { title = "Alpha" }, { title = "Beta" }, { title = "Gamma" } }
    app:feed("]s")
    flush(app)
    app:feed("]s")
    flush(app)
    t.eq(1, app:current().id)

    command(app, "jumps")
    local dialog = app:dialog()
    assert(dialog, "expected :jumps picker")
    local joined = table.concat(dialog.rows, "\n")
    assert(joined:find("current", 1, true), joined)
    assert(joined:find("−1", 1, true), joined)
    assert(joined:find("−2", 1, true), joined)
    app:feed("<Down>")
    app:feed("<Down>")
    app:feed("<CR>")
    flush(app)
    t.eq(3, app:current().id)

    app:feed("<C-i>")
    flush(app)
    t.eq(2, app:current().id)

    command(app, "clearjumps")
    _G._jumplist_count = nil
    lua(app, '_G._jumplist_count = #require("naive.jumplist").list()')
    t.eq(0, _G._jumplist_count)
    _G._jumplist_count = nil
    command(app, "jumps")
    t.eq(nil, app:dialog())
    t.eq("No jumps yet", app:notice())
  end)

  t.it("supports custom plugin locations and capacity limits", function(app)
    app:open("/a")
    _G._jumplist_probe = { visited = {} }
    lua(
      app,
      [[
      local j = require("naive.jumplist")
      local l = require("naive.locations")
      local prev = j.max
      j.max = 3
      for i = 1, 5 do
        j.push({
          label = "Custom " .. i,
          detail = "plugin",
          uri = "custom://" .. i,
          focus = function()
            _G._jumplist_probe.visited[#_G._jumplist_probe.visited + 1] = i
            return true
          end,
        })
      end
      local entries = j.list()
      _G._jumplist_probe.count = #entries
      _G._jumplist_probe.first = entries[1].label
      _G._jumplist_probe.last = entries[3].label
      _G._jumplist_probe.valid = l.valid(entries[3])
      j.back()
      j.back()
      j.forward()
      j.max = prev
      ]]
    )
    local probe = _G._jumplist_probe
    _G._jumplist_probe = nil
    t.eq(3, probe.count)
    t.eq("Custom 3", probe.first)
    t.eq("Custom 5", probe.last)
    t.eq(true, probe.valid)
    t.eq({ 5, 4, 5 }, probe.visited)
  end)

  t.it(
    "dispatches jump events through naive.locations.mark and lets a plugin replace the bundled jumplist",
    function(app)
      app:open("/a")
      _G._jump_events = {}
      lua(
        app,
        [[
      local seen = _G._jump_events
      naive.locations.jump:add(function(event)
        seen[#seen + 1] = event.location.label
      end)
      naive.locations.mark({ label = "First", uri = "custom://first", focus = function() return true end })
      seen.bundled_before = #require("naive.jumplist").list()
      naive.scope("jumplist", { clear = true }):close()
      naive.locations.mark({ label = "Second", uri = "custom://second", focus = function() return true end })
      seen.bundled_after = #require("naive.jumplist").list()
      ]]
      )
      local seen = _G._jump_events
      _G._jump_events = nil
      t.eq("First", seen[1])
      t.eq("Second", seen[2])
      t.eq(1, seen.bundled_before)
      t.eq(1, seen.bundled_after)
    end
  )
end)

t.it("cancels pending navigation and ignores old load completions", function()
  local timers, loads, stops = {}, {}, 0
  local clock <close> = t.stub(naive, {
    defer = function(ms, fn) t.eq(16, ms) timers[fn] = true end,
    cancel_timer = function(fn)
      assert(timers[fn])
      timers[fn], stops = nil, stops + 1
    end,
  })
  local sessions <close> = t.stub(naive.sessions, {
    list = t.session_list({ { id = 1, uuid = "one", active = true } }),
    load = function(_, done) loads[#loads + 1] = done end,
  })
  local windows <close> = t.stub(naive.windows, { list = function() return {} end })
  locations.jump({ session = 1, turn = 1 })
  assert(next(timers))
  locations.jump({ focus = function() return true end })
  t.eq(nil, next(timers))
  local turns = require("naive.turns")
  turns.reveal(1, "one", "first")
  loads[1]()
  turns.reveal(1, "one", "second")
  loads[1]()
  t.eq(nil, next(timers))
  t.eq(2, stops)
  loads[2]()
  assert(next(timers))
end)
