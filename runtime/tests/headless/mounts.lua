-- A plugin can save a selection, or just its text function, across redraws.
for _, failure in ipairs({ "Duplicate", "row failed" }) do
  local app = naive.headless.new({ width = 110, height = 24 })
  app:open("/work/project")
  app:feed("<Esc>")
  app:lua([[
    local ui = naive.ui
    calls, weak = 0, setmetatable({}, { __mode = "v" })
    local function list()
      local items = ui.buffer {}
      items:line("Test result", { id = 1 })
      if failure == "Duplicate" then items:line("Duplicate", { id = 1 }) end
      local function action() calls = calls + 1 end
      local function copy() action(); return "result" end
      weak.action, weak.copy = action, copy
      items:map("X", action)
      return items:view {
        key = "results", copy = copy,
        on_activate = action,
        render = function()
          if failure == "row failed" then error(failure) end
          return "Test result"
        end,
      }
    end
    naive.windows.open(naive.resources.create { render = list }, { split = "right" })
  ]])
  local x, y
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    y = (y or -1) + 1
    local at = line:find("Test result")
    if at then x = utf8.len(line:sub(1, at - 1)); break end
  end
  app:click(assert(x), y)
  app:feed("X")
  local function broken(code)
    local ok, err = pcall(app.lua, app, code)
    assert(not ok and tostring(err):find(failure, 1, true), tostring(err))
  end
  broken(([[
    assert(calls == 2, calls)
    saved = naive.ui.selection()
    key = saved.list
    assert(saved.text(saved.items) == "result")
    old = setmetatable({ weak.action, weak.copy }, { __mode = "v" })
    calls, failure = 0, %q
  ]]):format(failure))
  pcall(app.feed, app, "X")
  pcall(app.click, app, x, y)
  broken([[
    assert(not naive.ui.selection(key), "published failed list")
    assert(not saved.text(saved.items) and calls == 0, "stale action")
    collectgarbage("collect")
    collectgarbage("collect")
    assert(not next(old) and not next(weak), "held callbacks")
  ]])
  app:lua("failure = nil")
  app:lua([[
    assert(not saved.text(saved.items) and calls == 0)
    local current = assert(naive.ui.selection(key))
    assert(current.text(current.items) == "result")
  ]])
end

-- Reusing even the exact same spec and key cannot revive an old handle.
local root = naive.headless.new()
root:lua([[
  local ui = naive.ui
  local list = ui.list {
    key = "same", items = { { id = 1 } },
    render = function() return "First" end, on_activate = function() end,
  }
  ui.root(function() return list end)
]])
root:lua([[
  local rows = assert(naive.ui.selection("same"))
  text, items = rows.text, rows.items
  assert(text(items) == "First")
]])
root:lua([[
  assert(text(items) == nil)
  local rows = assert(naive.ui.selection("same"))
  assert(rows.text(rows.items) == "First")
]])

-- A hidden owner pins the resource across failures. An unsuccessful first
-- draw must never emit visible, even when the next layout fails earlier.
local app = naive.headless.new({ width = 120, height = 28 })
app:open("/work/project")
app:feed("<Esc>")
app:wait(50) -- Drain startup listeners before testing timers under failed redraws.
local ok, err = pcall(app.lua, app, [[
  closed, disposed, shown, hidden = 0, 0, 0, 0
  broken = true
  owners = setmetatable({}, { __mode = "v" })
  local session = naive.sessions.list()[1]
  for _, retained in ipairs({session.conversation, session.draft_resource}) do
    retained:on("dispose", function() lost_session = true end)
  end
  resource = naive.resources.get_or_create {
    uri = "test:shared",
    render = function(win)
      win.state.action = win.state.action or function() return win.id end
      owners[win.id] = win.state.action
      return naive.ui.list {
        key = "shared", items = { { id = 1 } }, on_activate = win.state.action,
        render = function() assert(not broken, "first draw"); return "Shared" end,
      }
    end,
    on_close = function() closed = closed + 1 end,
  }
  resource:on("visible", function() shown = shown + 1 end)
  resource:on("hidden", function() hidden = hidden + 1 end)
  resource:on("dispose", function() disposed = disposed + 1 end)
  naive.windows.open(resource, { split = "right" })
]])
assert(not ok and tostring(err):find("first draw"), tostring(err))
pcall(app.wait, app, 25)
app:lua([[
  assert(shown == 0 and hidden == 0 and not naive.resources.visible(resource))
  broken = false
]])
app:lua([[
  first = naive.windows.find { resource = resource }.id
  naive.windows.open(resource, { tab = true })
]])
app:wait(100)
app:lua([[
  second = naive.windows.find { resource = resource, visible = true }.id
  assert(first ~= second and not naive.windows.visible(first))
  assert(shown == 1 and hidden == 0, ("visible %d, hidden %d"):format(shown, hidden))
]])
local function failing(code)
  local success, message = pcall(app.lua, app, code)
  assert(not success and tostring(message):find("bad layout", 1, true), tostring(message))
  -- The failed draw after each timer interrupts wait. Drain both close
  -- and dispose, plus any visibility events, before checking the counters.
  for _ = 1, 5 do pcall(app.wait, app, 5) end
end
failing('restore = naive.ui.compose; naive.ui.compose = function() error("bad layout") end')
failing("naive.windows.close(second)")
failing([[
  assert(closed == 1 and disposed == 0 and hidden == 1)
  collectgarbage("collect")
  assert(naive.resources.states(resource)[first] and owners[first] and not owners[second])
  naive.windows.close(first)
]])
failing([[
  collectgarbage("collect")
  assert(closed == 2 and disposed == 1 and shown == 1 and hidden == 1)
  assert(not next(owners) and not lost_session)
]])
app:lua("naive.ui.compose = restore")
app:wait(25)
app:lua("assert(closed == 2 and disposed == 1 and not pcall(naive.windows.open, resource))")

-- Visual motions only need positions and IDs. Public snapshots still
-- detach the items from the buffer that owns the local keymap.
local motion = naive.headless.new()
motion:open("/work/project")
motion:feed("<Esc>")
motion:lua([[
  local ui = naive.ui
  local items = ui.buffer {}
  for i = 1, 10000 do items:line("Item " .. i) end
  items:map("X", function() end)
  local view = items:view { key = "report" }
  ui.root(function() return view end)
  local move = table.move
  copies = 0
  table.move = function(source, first, last, ...)
    if source == items then copies = copies + last - first + 1 end
    return move(source, first, last, ...)
  end
]])
motion:feed("ggvjj")
motion:lua([[
  assert(copies == 0, copies)
  local rows = naive.ui.selection()
  assert(rows.cursor == 3 and rows.anchor == 1 and #rows.items == 3)
  assert(#rows.all == 10000 and not rows.all.keys)
]])

-- A broken split disappears but the native fallback still shows the active
-- conversation and its draft. Repeated failures must not duplicate events.
local fallback = naive.headless.new({ width = 110, height = 24 })
fallback:open("/work/project")
fallback:submit("hello")
fallback:notify("reply", { session = 1, text = "Still on screen" })
fallback:lua([[
  local s = naive.sessions.list()[1]
  chat, draft = s.conversation, s.draft_resource
  plugin = naive.resources.create { render = function() return naive.ui.text("Plugin") end }
  naive.windows.open(plugin, { split = "right" })
]])
fallback:wait(50)
fallback:lua([[
  events = {}
  for name, r in pairs({ chat = chat, draft = draft, plugin = plugin }) do
    assert(naive.resources.visible(r), name)
    for _, event in ipairs({ "visible", "hidden", "dispose" }) do
      r:on(event, function() events[#events + 1] = name .. ":" .. event end)
    end
  end
  function check(shown)
    assert(naive.resources.visible(chat) and naive.resources.visible(draft), "native panes hidden")
    assert(naive.resources.visible(plugin) == shown)
    assert(naive.windows.visible(naive.windows.find { resource = plugin }.id) == shown)
  end
]])
local function fail(code)
  local ok, err = pcall(fallback.lua, fallback, code)
  assert(not ok and tostring(err):find("bad layout", 1, true), tostring(err))
end
fail('restore = naive.ui.compose; naive.ui.compose = function() error("bad layout") end')
fail("check(false)")
fallback:lua("check(false); naive.ui.compose = restore")
-- Listeners run as separate actions. Drain them after redraws can succeed.
fallback:wait(100)
fallback:lua([[
  check(true)
  local log = table.concat(events, ",")
  assert(log == "plugin:hidden,plugin:visible", log)
]])
