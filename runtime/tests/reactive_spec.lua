local t = require("test")
local state, tasks = naive.state, naive.task

t.it("pulls diamonds once, switches dependencies and cuts equal outputs", function()
  local a, b, choose = state.atom(1), state.atom(9), state.atom(true)
  local left = state.computed(function()
    return a:get() + 1
  end)
  local right = state.computed(function()
    return a:get() * 2
  end)
  local calls, seen = 0, {}
  local total = state.computed(function()
    calls = calls + 1
    return { value = choose:get() and left:get() + right:get() or b:get() }
  end, { equals = state.shallow_equal })
  local stop = state.effect(function()
    local n = total:get().value
    table.insert(seen, n)
    return function()
      table.insert(seen, -n)
    end
  end)
  state.batch(function()
    a:set(8)
    state.batch(function()
      a:update(function()
        return 2
      end)
    end)
    t.eq(7, total:get().value)
    t.eq({ 4 }, seen)
  end)
  b:set(7)
  choose:set(false)
  a:set(0)
  t.eq(3, calls)
  b:set(8)
  stop()
  stop()
  b:set(9)
  t.eq({ 4, -4, 7, -7, 8, -8 }, seen)
end)

t.it("recovers from cycles and failed batches and isolates watcher reads", function()
  local a, b = state.atom(0), state.atom(false)
  local c
  c = state.computed(function()
    return b:get() and 1 or c:get()
  end)
  local ok, err = pcall(c.get, c)
  assert(not ok and tostring(err):find("cycle"))
  b:set(true)
  t.eq(1, c:get())
  local seen = {}
  local stop = state.watch(a, function(n, old)
    b:get()
    table.insert(seen, { n, old })
  end, { immediate = true })
  b:set(false)
  assert(not pcall(state.batch, function()
    a:set(1)
    error("bad batch")
  end))
  a:set(2)
  stop()
  a:set(3)
  t.eq({ { 0 }, { 1, 0 }, { 2, 1 } }, seen)
end)

t.it("filters, debounces and detaches listeners on stop or cancellation", function()
  local stream = naive.stream.new()
  local timers, cancelled, seen = {}, {}, {}
  local stub <close> = t.stub(naive, {
    defer = function(ms, fn)
      t.eq(9, ms)
      table.insert(timers, fn)
    end,
    cancel_timer = function(fn)
      cancelled[fn] = true
    end,
  })
  local stop = stream
    :filter(function(v)
      return v > 1
    end)
    :debounce(9)
    :on(function(v)
      table.insert(seen, v)
    end)
  local task = tasks.spawn(function()
    table.insert(
      seen,
      stream:next(function(v)
        return v == 3
      end)
    )
  end)
  stream:emit(1)
  stream:emit(2)
  stream:emit(3)
  assert(cancelled[timers[1]])
  timers[1]()
  timers[2]()
  stream:emit(4)
  stop()
  assert(cancelled[timers[3]])
  task:cancel()
  local matched = 0
  tasks
    .spawn(function()
      stream:next(function()
        matched = matched + 1
        return true
      end)
    end)
    :cancel()
  stream:emit(5)
  t.eq(0, matched)
  t.eq({ 3, 3 }, seen)
end)

t.it("clears named scopes by role, including stream tasks and nested finalizers", function()
  local events, log = naive.stream.new(), {}
  local function record(v)
    table.insert(log, v)
  end
  local group = naive.scope("demo", { clear = true, role = "client" })
  local demo = naive.hook.new()
  local other = naive.scope("demo", { role = "daemon" })
  other:on(demo, function()
    record("daemon")
  end)
  group:on(demo, function()
    record("client")
  end)
  group:defer(function()
    record("parent")
  end)
  group:child():defer(function()
    record("child")
  end)
  group:latest(events, function(value)
    local guard <close> = setmetatable({}, {
      __close = function()
        record(-value)
      end,
    })
    record(value)
    tasks.wait(function()
      return function()
        record("stop")
      end
    end)
  end)
  events:emit(1)
  events:emit(2)
  naive.scope("demo", { clear = true, role = "client" })
  events:emit(3)
  demo:run({})
  group:clear()
  naive.scope("demo", { clear = true }):close()
  demo:run({})
  do
    local scope <close> = naive.scope()
    scope:defer(function()
      record("done")
    end)
  end
  t.eq({ 1, "stop", -1, 2, "stop", -2, "child", "parent", "daemon", "done" }, log)
end)

t.it("runs latest only for changed values, and releases resources on close", function()
  local a, log = state.atom(1), {}
  local s = naive.scope()
  s:latest(a, function(v)
    table.insert(log, v)
    tasks.wait(function()
      return function()
        table.insert(log, -v)
      end
    end)
  end, { immediate = true })
  s:effect(function()
    table.insert(log, "start")
    return function()
      table.insert(log, "end")
    end
  end)
  a:set(1)
  a:set(2)
  s:close()
  a:set(3)
  t.eq({ 1, "start", -1, 2, "end", -2 }, log)
end)

t.it("tracks only displayed values and rejects side effects inside render", function(app)
  local a, b = state.atom(1), naive.stream.new()
  local enabled = true
  local derived = state.computed(function()
    return a:get() % 2
  end)
  local count, renders = 0, 0
  local root = naive.ui.root()
  naive.ui.root(function(ctx)
    renders = renders + 1
    if enabled then
      derived:get()
    end
    for _, fn in ipairs {
      function()
        a:set(1)
      end,
      function()
        a:update(print)
      end,
      function()
        state.watch(a, print)
      end,
      function()
        state.effect(print)
      end,
      function()
        b:on(print)
      end,
      function()
        b:emit(1)
      end,
      function()
        tasks.spawn(print)
      end,
      function()
        naive.scope()
      end,
    } do
      local ok, err = pcall(fn)
      assert(not ok and tostring(err):find("during render"), tostring(err))
    end
    return root(ctx)
  end)
  app:open("/demo")
  naive.sessions.list = t.session_list({ assert(app:current()) })
  app:panes(96, 24)
  assert(renders > 0 and not (app:notice() or ""):find("Lua"))
  local stub <close> = t.stub(naive.ui, {
    redraw = function()
      count = count + 1
    end,
  })
  a:set(3)
  t.eq(0, count)
  a:set(4)
  t.eq(1, count)
  enabled = false
  local before = renders
  app:panes(90, 24)
  assert(renders > before, app:notice() or "no render")
  count = 0
  a:set(5)
  t.eq(0, count)
end)

t.it("isolates session state across hosts and publishes current readiness", function(app)
  app:open("/old")
  local s = assert(app:current())
  local item = naive.sessions.state(s)
  local mounted = assert(app:current())
  mounted.host, mounted.cwd = "mounted", "/other"
  local other = naive.sessions.state(mounted)
  for _, name in ipairs { "schedules", "waits.session", "waits.poll:activity", "waits.poll:pull_request" } do
    naive.scope(name, { clear = true }):close()
  end
  naive.scope("session_view", { clear = true }):close()
  naive.scope("jumplist", { clear = true }):close()
  naive.scope("moves", { clear = true }):close()
  local clock <close> = t.stub(naive, { defer = function(_, callback) callback() end })
  t.host.route("session.enter", { session = s })
  naive.sessions.events.directory_requested:emit({ session = s, cwd = "/new" })
  t.eq("/new", item:get().cwd)
  t.eq("/other", other:get().cwd)
  t.eq(s.id, naive.workspace.active_session:get())
  t.host.route("backend.options", { backend = "demo" })
  assert(naive.backends.options_ready:get().demo)
  assert(naive.bridge.connected:get())
end)

t.it("cancels spawned descendants and treats a muted scope as inert", function()
  local stream, cancelled = naive.stream.new(), {}
  local scope = naive.scope()
  scope:latest(stream, function(value)
    tasks.spawn(function()
      tasks.wait(function()
        return function()
          table.insert(cancelled, value)
        end
      end)
    end)
  end)
  stream:emit("old")
  stream:emit("new")
  scope:close()
  t.eq({ "old", "new" }, cancelled)
  local role = naive.role
  naive.role = "client"
  local muted = naive.scope("inactive", { role = "daemon" })
  naive.role = role
  local n = 0
  local function count()
    n = n + 1
  end
  muted:defer(count)
  muted:child():effect(count)
  muted:on(stream, count)
  muted:spawn(count)
  stream:emit("hidden")
  muted:close()
  t.eq(0, n)
end)

t.it("keeps a failed computed live and prevents suspended batches", function()
  local a, seen = state.atom(0), {}
  local c = state.computed(function()
    local n = a:get()
    assert(n ~= 1, "temporary")
    return n
  end)
  local stop = state.watch(c, function(n)
    table.insert(seen, n)
  end)
  assert(not pcall(a.set, a, 1))
  a:set(2)
  local ok
  tasks.spawn(function()
    ok = pcall(state.batch, function()
      naive.sleep(100)
    end)
  end)
  t.eq(false, ok)
  a:set(3)
  stop()
  t.eq({ 2, 3 }, seen)
end)

local open_resource
naive.keymap.set("n", "Z", function()
  if open_resource then
    naive.windows.open(open_resource, { split = "right" })
  else
    naive.windows.close()
  end
end)

t.it("publishes visibility and closes a resource scope at disposal", function(app)
  naive.g.statusline_git = false
  app:open("/demo")
  naive.sessions.list = t.session_list({ assert(app:current()) })
  app:panes(120, 24)
  local queue = {}
  local stub <close> = t.stub(naive, {
    defer = function(ms, fn)
      if ms == 0 then
        table.insert(queue, fn)
      end
    end,
  })
  local function drain()
    while #queue > 0 do
      table.remove(queue, 1)()
    end
  end
  local resource = naive.resources.create {
    render = function(win)
      local node = naive.ui.input { key = win:key("sample"), initial = "Demo", on_submit = function() end }
      assert(type(node) == "table")
      return node
    end,
  }
  local visibility = naive.resources.visibility(resource)
  local scope = naive.resources.scope(resource)
  local closed = 0
  scope:defer(function()
    closed = closed + 1
  end)
  open_resource = resource
  app:feed("Z")
  app:panes(120, 24)
  drain()
  assert(visibility:get(), app:notice())
  open_resource = nil
  app:feed("Z")
  app:panes(120, 24)
  drain()
  t.eq({ false, true, 1 }, { visibility:get(), scope.closed, closed })
end)

t.it("retries an initially failed computed on every read until it recovers", function()
  local input, calls = state.atom(0), 0
  local value = state.computed(function()
    calls = calls + 1
    local n = input:get()
    assert(n > 0, "positive input required")
    return n * 2
  end)
  for attempt = 1, 2 do
    local ok, err = pcall(value.get, value)
    assert(not ok and tostring(err):find("positive input required"), "expected failure on read " .. attempt)
  end
  t.eq(2, calls)
  input:set(3)
  t.eq(6, value:get())
  t.eq(6, value:get())
  t.eq(3, calls)
end)

t.it("recovers a failed branch when its newly read input is fixed", function()
  local branch, input = state.atom(false), state.atom(0)
  local value = state.computed(function()
    if not branch:get() then
      return 1
    end
    local n = input:get()
    assert(n > 0, "bad input")
    return n
  end)
  local seen = {}
  local stop = state.watch(value, function(v)
    table.insert(seen, v)
  end)
  local ok, err = pcall(branch.set, branch, true)
  assert(not ok and tostring(err):find("bad input"))
  assert(not pcall(value.get, value))
  input:set(7)
  stop()
  t.eq({ 7 }, seen)
end)

t.it("keeps false demand across identical root compositions without another timer", function(app)
  app:open("/demo")
  naive.sessions.list = t.session_list({ assert(app:current()) })
  naive.g.statusline_git = false
  local root = naive.ui.root()
  local target, request = naive.ui.demand()
  local enabled = true
  naive.ui.root(function(ctx)
    if enabled then
      request(false)
    end
    return root(ctx)
  end)
  local queue = {}
  local stub <close> = t.stub(naive, {
    defer = function(ms, fn)
      if ms == 0 then
        table.insert(queue, fn)
      end
    end,
  })
  app:panes(100, 24)
  for _, fn in ipairs(queue) do
    fn()
  end
  t.eq(false, target:get())
  queue = {}
  app:panes(101, 24)
  t.eq(0, #queue)
  enabled = false
  app:panes(100, 24)
  for _, fn in ipairs(queue) do
    fn()
  end
  t.eq(nil, target:get())
end)

t.it("keeps window demand until the last window omits it", function(app)
  naive.g.statusline_git = false
  app:open("/demo")
  naive.sessions.list = t.session_list({ assert(app:current()) })
  app:panes(120, 24)
  local target, request = naive.ui.demand()
  local queue, draws = {}, 0
  local stub <close> = t.stub(naive, {
    defer = function(ms, fn)
      if ms == 0 then
        table.insert(queue, fn)
      end
    end,
  })
  open_resource = naive.resources.create {
    render = function(win)
      draws = draws + 1
      request("visible")
      local node = naive.ui.input { key = win:key("demand"), on_submit = function() end }
      assert(type(node) == "table")
      return node
    end,
  }
  app:feed("Z")
  app:panes(120, 24)
  for _, fn in ipairs(queue) do
    fn()
  end
  t.eq("visible", target:get())
  local before = draws
  queue = {}
  app:panes(121, 24)
  assert(draws > before)
  t.eq(0, #queue)
  open_resource = nil
  app:feed("Z")
  app:panes(120, 24)
  for _, fn in ipairs(queue) do
    fn()
  end
  t.eq(nil, target:get())
end)

t.it("updates requests and background without resetting revisions or mixing UUIDs", function(app)
  app:open("/demo")
  local s = assert(app:current())
  local live = naive.sessions.state(s)
  local revision = live:get().revision
  naive.scope("sounds", { clear = true }):close()
  naive.scope("notifications", { clear = true }):close()
  naive.scope("idle", { clear = true }):close()
  local clock <close> = t.stub(naive, { defer = function(_, callback) callback() end })
  s.status = "needs_input"
  naive.sessions.events.request:emit({ session = s, request_id = "approve" })
  t.eq({ "needs_input", revision }, { live:get().status, live:get().revision })
  s.background = 3
  t.host.route("session.background", { session = s })
  t.eq({ 3, revision }, { live:get().background, live:get().revision })
  local replacement = assert(app:current())
  replacement.uuid = "replacement"
  local second = naive.sessions.state(replacement)
  assert(second ~= live)
  naive.sessions.events.request:emit({ session = s, request_id = "late" })
  t.eq("replacement", second:get().uuid)
  t.eq(replacement.status, second:get().status)
end)
