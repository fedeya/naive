local t = require("test")
local tasks = naive.task
local action, timers
naive.keymap.set("n", "P", function()
  action()
end)
naive.keymap.set("n", "T", function()
  local ready = timers
  timers = {}
  for _, done in ipairs(ready) do
    done()
  end
end)

local gif = "GIF89a\1\0\1\0\128\0\0\0\0\0\255\255\255,\0\0\0\0\1\0\1\0\0\2\2D\1\0;"

t.it("finishes concurrent previews and originals after cancellation and bad input", function(app)
  timers = {}
  naive.defer = function(_, done)
    timers[#timers + 1] = done
  end
  local completed, cancelled = 0, false
  action = function()
    local task = tasks.spawn(function()
      naive.image.decode(gif)
      cancelled = true
    end)
    task:cancel()
    local requests = {}
    for i = 1, 8 do
      requests[i] = function()
        local preview = assert(naive.image.decode(gif))
        t.eq({ 1, 1 }, { naive.image.resolution(preview) })
        local original = assert(naive.image.original(preview))
        t.eq(1, original.width)
        t.eq({ 1, 1 }, { naive.image.resolution(original) })
        original.graphic:release()
        t.eq(nil, naive.image.resolution(original))
        completed = completed + 1
      end
    end
    requests[9] = function()
      t.eq(nil, naive.image.decode("broken"))
    end
    tasks.all(requests)
    naive.notify("finished")
  end
  app:feed("P")
  t.eq(0, completed)
  for _ = 1, 1000 do
    if #timers == 0 then
      break
    end
    app:feed("T")
  end
  t.eq("finished", app:notice())
  t.eq(8, completed)
  t.eq(false, cancelled)
  t.eq(0, #timers)
end)
