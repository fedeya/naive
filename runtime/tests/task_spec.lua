local t = require("test")
local tasks = naive.task
local action, tick
naive.keymap.set("n", "P", function() action() end)
naive.keymap.set("n", "T", function() tick() end)

t.describe("Async actions", function()
  t.it("asks for text and selects an item in one action", function(app)
    action = function()
      local text = naive.ui.input("Name")
      local choice = naive.ui.select({ text, "Other" })
      naive.notify("Hello " .. choice)
    end
    app:feed("P")
    assert(app:dialog().title:find("Name"))
    app:filter("Ada")
    app:feed("<CR>")
    assert(app:dialog().rows[1]:find("Ada"))
    app:feed("<CR>")
    t.eq("Hello Ada", app:notice())
    t.eq(nil, app:dialog())
  end)

  t.it("resumes once on dismissal", function(app)
    local count = 0
    action = function()
      if naive.ui.select({ "item" }) == nil then count = count + 1 end
      if naive.ui.input("Name") == nil then count = count + 1 end
    end
    app:feed("P")
    app:feed("<C-c>")
    app:feed("<Esc>")
    t.eq(2, count)
    t.eq(nil, app:dialog())
  end)

  t.it("joins a suspended task and preserves multiple returns", function(app)
    action = function()
      local task = tasks.spawn(function()
        return naive.ui.input("Value"), nil, "end"
      end)
      local first, middle, last = task:join()
      assert(middle == nil)
      naive.notify(first .. last)
    end
    app:feed("P")
    app:filter("start")
    app:feed("<CR>")
    t.eq("startend", app:notice())
  end)

  t.it("supports inline completion, nil slots and task errors", function(app)
    action = function()
      local values = table.pack(tasks.all({
        function() return nil end,
        function() return false end,
        function() return "last" end,
      }))
      t.eq({ n = 3, [2] = false, [3] = "last" }, values)
      t.eq(0, select("#", tasks.all({})))
      local task = tasks.spawn(function() error("failed") end)
      local ok, err = pcall(function() task:join() end)
      assert(not ok and tostring(err):find("failed"))
      naive.notify("ok")
    end
    app:feed("P")
    t.eq("ok", app:notice())
  end)

  t.it("cancels nested waits and ignores stale completions", function(app)
    local resumed = false
    naive.defer = function(_, callback) tick = callback end
    action = function()
      local task = tasks.spawn(function()
        tasks.all({ function() naive.sleep(10) resumed = true end })
      end)
      task:cancel()
      task:cancel()
      local ok, err = pcall(function() task:join() end)
      assert(not ok and tostring(err):find("cancelled"))
      naive.notify("cancelled")
    end
    app:feed("P")
    t.eq("cancelled", app:notice())
    app:feed("T")
    t.eq(false, resumed)
  end)

  t.it("adapts callbacks and rejects stale replies after a new wait", function(app)
    action = function()
      local first = tasks.wait(function(done)
        tick = done
        done("first")
      end)
      local second = tasks.wait(function(done)
        local previous = tick
        tick = function()
          previous("stale")
          done("second")
        end
      end)
      naive.notify(first .. second)
    end
    app:feed("P")
    app:feed("T")
    t.eq("firstsecond", app:notice())
  end)

  t.it("cleans up a dialog when an immediate result wins", function(app)
    action = function()
      local winner = tasks.race({
        function() return naive.ui.input("Name") end,
        function() return "ready" end,
      })
      naive.notify(winner)
    end
    app:feed("P")
    t.eq("ready", app:notice())
    t.eq(nil, app:dialog())
  end)

  t.it("requires an action to suspend", function()
    assert(not pcall(naive.sleep, 1))
    local ran = false
    tasks.spawn(function() ran = true end)
    assert(ran)
  end)
end)

t.it("removes the actual timer on cancellation", function(app)
  local scheduled, removed
  local stub <close> = t.stub(naive, {
    defer = function(ms, callback) scheduled = { ms, callback } end,
    cancel_timer = function(callback) removed = callback end,
  })
  action = function()
    tasks.spawn(function() naive.sleep(4321) end):cancel()
  end
  app:feed("P")
  t.eq(4321, scheduled[1])
  assert(removed == scheduled[2])
end)

t.it("never retries cancellation and preserves successful returns", function()
  local task = tasks.spawn(function() naive.sleep(10000) end)
  task:cancel()
  local n, attempts = 0, 0
  tasks.spawn(function()
    local ok, err = pcall(tasks.retry, {times=4}, function()
      n = n + 1
      task:join()
    end)
    assert(not ok and tasks.is_cancelled(err))
    local x, y, z = tasks.retry({times=2, delay=function(i, reason)
      assert(i == 1 and reason == "retry")
      return 0
    end}, function()
      attempts = attempts + 1
      if attempts == 1 then error("retry",0) end
      return "good", nil, 7
    end)
    if x == "good" and not y and z == 7 then attempts = 3 end
  end)
  t.eq({1,3},{n, attempts})
end)

t.it("cancels the losing wait and distinguishes timeout from cancellation", function()
  local timers, cancelled = {}, {}
  local result
  local stub <close> = t.stub(naive, {
    defer = function(ms, fn) timers[ms] = fn end,
    cancel_timer = function(fn) cancelled[fn] = true end,
  })
  tasks.spawn(function()
    local ok, err = pcall(tasks.timeout, 20, function() naive.sleep(90) end)
    result = not ok and not tasks.is_cancelled(err) and tostring(err)
  end)
  timers[20]()
  assert(cancelled[timers[90]])
  t.eq("task timed out", result)
end)

t.it("reports unobserved failures next tick and leaves handled outcomes silent", function()
  local queue, errors = {}, {}
  local stub <close> = t.stub(naive, {
    defer = function(ms, fn)
      t.eq(0, ms)
      table.insert(queue, fn)
    end,
  })
  local scope <close> = naive.scope()
  local topic = naive.stream.new()
  tasks.spawn(function() error("unjoined", 0) end)
  scope:spawn(function() naive.sleep(0) error("managed", 0) end)
  scope:latest(topic, function() error("latest", 0) end)
  topic:emit(true)
  local joined = tasks.spawn(function() error("joined", 0) end)
  local cancelled = tasks.spawn(function() tasks.wait(function() end) end)
  cancelled:cancel()
  tasks.spawn(function() cancelled:join() end)
  local function fail() error("handled", 0) end
  tasks._invoke(function()
    assert(not pcall(joined.join, joined))
    assert(not pcall(tasks.all, { fail }))
    assert(not pcall(tasks.race, { fail }))
  end)
  while #queue > 0 do
    local ok, err = pcall(table.remove(queue, 1))
    if not ok then table.insert(errors, err) end
  end
  t.eq({ "unjoined", "latest", "managed" }, errors)
end)
