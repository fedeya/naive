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
    assert(not pcall(tasks.spawn, function() end))
  end)
end)
