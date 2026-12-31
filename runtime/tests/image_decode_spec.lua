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
local animated_gif = "GIF89a\1\0\1\0\128\0\0\255\0\0\0\0\255"
  .. "\33\255\11NETSCAPE2.0\3\1\0\0\0"
  .. "\33\249\4\0\4\0\0\0,\0\0\0\0\1\0\1\0\0\2\2D\1\0"
  .. "\33\249\4\0\6\0\0\0,\0\0\0\0\1\0\1\0\0\2\2L\1\0;"

t.it("decodes animated gif frames with delays and releases them", function(app)
  timers = {}
  naive.defer = function(_, done)
    timers[#timers + 1] = done
  end
  local result
  action = function()
    local still = assert(naive.image.decode(gif))
    t.eq(nil, still.animated)
    t.eq(nil, naive.image.frames(still))

    local preview = assert(naive.image.decode(animated_gif))
    t.eq(true, preview.animated)
    local anim = assert(naive.image.frames(preview))
    t.eq(1, anim.width)
    t.eq(1, anim.height)
    t.eq(0, anim.loops)
    t.eq(2, #anim.frames)
    t.eq(40, anim.frames[1].delay_ms)
    t.eq(60, anim.frames[2].delay_ms)
    assert(anim.frames[1].rgba ~= anim.frames[2].rgba)
    t.eq({ 1, 1 }, { naive.image.resolution(anim.frames[1]) })
    t.eq({ 1, 1 }, { naive.image.resolution(anim.frames[2]) })
    anim:release()
    t.eq(nil, naive.image.resolution(anim.frames[1]))
    t.eq(nil, naive.image.resolution(anim.frames[2]))
    result = "ok"
  end
  app:feed("P")
  for _ = 1, 1000 do
    if #timers == 0 then
      break
    end
    app:feed("T")
  end
  t.eq("ok", result)
  t.eq(0, #timers)
end)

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
