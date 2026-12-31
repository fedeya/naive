local t = require("test")
local tasks = naive.task
local action
naive.keymap.set("n", "P", function()
  action()
end)
local gif = "GIF89a\1\0\1\0\128\0\0\0\0\0\255\255\255,\0\0\0\0\1\0\1\0\0\2\2D\1\0;"
local animated_gif = "GIF89a\1\0\1\0\128\0\0\255\0\0\0\0\255"
  .. "\33\255\11NETSCAPE2.0\3\1\0\0\0"
  .. "\33\249\4\0\4\0\0\0,\0\0\0\0\1\0\1\0\0\2\2D\1\0"
  .. "\33\249\4\0\6\0\0\0,\0\0\0\0\1\0\1\0\0\2\2L\1\0;"

t.it("decodes animated gif frames with delays and releases them", function(app)
  local defer = naive.defer
  naive.defer = function(ms, ...)
    assert(ms ~= 10, "worker scheduled a polling timer")
    return defer(ms, ...)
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
  app:workers()
  naive.defer = defer
  t.eq("ok", result)
end)

t.it("retains visible inline animations without churn and evicts offscreen ones", function(app)
  local images = require("naive.images")
  local orig_frames = naive.image.frames
  local decodes, released = {}, {}
  naive.image.frames = function(thumb)
    local key = thumb.graphic
    decodes[key] = (decodes[key] or 0) + 1
    return {
      width = 1,
      height = 1,
      loops = 0,
      frames = {
        { width = 1, height = 1, columns = 1, rows = 1, rgba = "AAAA/w==", delay_ms = 50, frame = 1 },
        { width = 1, height = 1, columns = 1, rows = 1, rgba = "////AA==", delay_ms = 50, frame = 2 },
      },
      release = function()
        released[key] = (released[key] or 0) + 1
      end,
    }
  end

  local thumbs = {}
  for i = 1, 10 do
    thumbs[i] = { graphic = ("visible-gif-%02d"):format(i), animated = true, width = 1, height = 1 }
  end

  local function pass(now, list)
    local results = {}
    action = function()
      for _, thumb in ipairs(list) do
        local frame, delay = images.animate(thumb, now)
        results[thumb.graphic] = { frame = frame, delay = delay }
      end
    end
    app:feed("P")
    app:timers()
    app:timers()
    app:workers()
    return results
  end

  for step = 1, 6 do
    pass(100 + step * 10, thumbs)
  end
  for i = 1, 8 do
    t.eq(1, decodes[thumbs[i].graphic])
    t.eq(nil, released[thumbs[i].graphic])
  end
  t.eq(nil, decodes[thumbs[9].graphic])
  t.eq(nil, decodes[thumbs[10].graphic])

  local reverse = {}
  for i = 10, 1, -1 do
    reverse[#reverse + 1] = thumbs[i]
  end
  pass(200, reverse)
  pass(250, reverse)
  for i = 1, 8 do
    t.eq(1, decodes[thumbs[i].graphic])
    t.eq(nil, released[thumbs[i].graphic])
  end
  t.eq(nil, decodes[thumbs[9].graphic])

  local probe = pass(600, { thumbs[9] })
  t.eq(16, probe[thumbs[9].graphic].delay)
  pass(616, { thumbs[9] })
  t.eq(1, decodes[thumbs[9].graphic])
  t.eq(1, released[thumbs[8].graphic])

  naive.image.frames = orig_frames
end)

t.it("schedules remaining cooldown when animation probe is rate-limited", function(app)
  local images = require("naive.images")
  local orig_frames = naive.image.frames
  local decodes, released = {}, {}
  naive.image.frames = function(thumb)
    local key = thumb.graphic
    decodes[key] = (decodes[key] or 0) + 1
    return {
      width = 1,
      height = 1,
      loops = 0,
      frames = {
        { width = 1, height = 1, columns = 1, rows = 1, rgba = "AAAA/w==", delay_ms = 50, frame = 1 },
        { width = 1, height = 1, columns = 1, rows = 1, rgba = "////AA==", delay_ms = 50, frame = 2 },
      },
      release = function()
        released[key] = (released[key] or 0) + 1
      end,
    }
  end

  local thumbs = {}
  for i = 1, 9 do
    thumbs[i] = { graphic = ("cooldown-gif-%02d"):format(i), animated = true, width = 1, height = 1 }
  end

  local function pass(now, list)
    local results = {}
    action = function()
      for _, thumb in ipairs(list) do
        local frame, delay = images.animate(thumb, now)
        results[thumb.graphic] = { frame = frame, delay = delay }
      end
    end
    app:feed("P")
    app:timers()
    app:timers()
    app:workers()
    return results
  end

  local cached = {}
  for i = 1, 8 do
    cached[i] = thumbs[i]
  end
  for step = 1, 5 do
    pass(100 + step * 10, cached)
  end
  for i = 1, 8 do
    t.eq(1, decodes[thumbs[i].graphic])
  end

  local reverse = { thumbs[9] }
  for i = 8, 1, -1 do
    reverse[#reverse + 1] = thumbs[i]
  end
  local initial_probe = pass(250, reverse)
  t.eq(16, initial_probe[thumbs[9].graphic].delay)

  local rate_limited = pass(300, { thumbs[9] })
  t.eq(200, rate_limited[thumbs[9].graphic].delay)
  t.eq(nil, decodes[thumbs[9].graphic])

  pass(300 + rate_limited[thumbs[9].graphic].delay, { thumbs[9] })
  t.eq(1, decodes[thumbs[9].graphic])
  t.eq(1, released[thumbs[8].graphic])

  naive.image.frames = orig_frames
end)

t.it("retries remaining visible animations after failed decodes free a slot", function(app)
  local images = require("naive.images")
  local orig_frames = naive.image.frames
  local orig_redraw = naive.ui.redraw
  local decodes, redraws = {}, 0
  naive.ui.redraw = function(...)
    redraws = redraws + 1
    return orig_redraw(...)
  end
  naive.image.frames = function(thumb)
    local key = thumb.graphic
    decodes[key] = (decodes[key] or 0) + 1
    if key == "good-gif-03" then
      return {
        width = 1,
        height = 1,
        loops = 0,
        frames = {
          { width = 1, height = 1, columns = 1, rows = 1, rgba = "AAAA/w==", delay_ms = 50, frame = 1 },
          { width = 1, height = 1, columns = 1, rows = 1, rgba = "////AA==", delay_ms = 50, frame = 2 },
        },
      }
    end
    return nil
  end

  local thumbs = {
    { graphic = "bad-gif-01", animated = true, width = 1, height = 1 },
    { graphic = "bad-gif-02", animated = true, width = 1, height = 1 },
    { graphic = "good-gif-03", animated = true, width = 1, height = 1 },
  }

  local function pass(now)
    local results = {}
    action = function()
      for _, thumb in ipairs(thumbs) do
        local frame, delay = images.animate(thumb, now)
        results[thumb.graphic] = { frame = frame, delay = delay }
      end
    end
    app:feed("P")
    app:timers()
    app:timers()
    app:workers()
    return results
  end

  pass(100)
  t.eq(1, decodes["bad-gif-01"])
  t.eq(1, decodes["bad-gif-02"])
  t.eq(nil, decodes["good-gif-03"])
  assert(redraws >= 1, "expected failed animation decodes to trigger a redraw")

  redraws = 0
  pass(110)
  t.eq(1, decodes["bad-gif-01"])
  t.eq(1, decodes["bad-gif-02"])
  t.eq(1, decodes["good-gif-03"])

  local playing = pass(120)
  t.eq(50, playing["good-gif-03"].delay)
  t.eq(1, decodes["bad-gif-01"])
  t.eq(1, decodes["bad-gif-02"])

  naive.image.frames = orig_frames
  naive.ui.redraw = orig_redraw
end)

t.it("finishes concurrent previews and originals after cancellation and bad input", function(app)
  local defer = naive.defer
  naive.defer = function(ms, ...)
    assert(ms ~= 10, "worker scheduled a polling timer")
    return defer(ms, ...)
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
  app:workers()
  naive.defer = defer
  t.eq("finished", app:notice())
  t.eq(8, completed)
  t.eq(false, cancelled)
end)
