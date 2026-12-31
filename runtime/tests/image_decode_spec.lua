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
    t.eq(nil, preview.animated)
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

t.it("retains visible inline animations without churn and immediately evicts offscreen ones", function(app)
  local images = require("naive.images")
  local orig_frames = naive.image.frames
  local decodes, released = {}, {}
  naive.image.frames = function(source)
    local key = source.graphic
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
    thumbs[i] = { graphic = ("visible-gif-%02d"):format(i), width = 1, height = 1 }
  end

  local function frame(now, list)
    local results = {}
    action = function()
      local rows = {}
      for _, thumb in ipairs(list) do
        local f, delay = images.animate(thumb, now)
        results[thumb.graphic] = { frame = f, delay = delay }
        rows[thumb.graphic] = { missing = false, animated = true }
      end
      naive.image.on_visible(rows)
    end
    app:feed("P")
    app:timers()
    app:timers()
    app:workers()
    return results
  end

  for step = 1, 6 do
    frame(100 + step * 10, thumbs)
  end
  local loaded, total_released = 0, 0
  for i = 1, 10 do
    if decodes[thumbs[i].graphic] then
      t.eq(1, decodes[thumbs[i].graphic])
      loaded = loaded + 1
    end
    total_released = total_released + (released[thumbs[i].graphic] or 0)
  end
  t.eq(8, loaded)
  t.eq(0, total_released)

  local uncached
  for i = 1, 10 do
    if not decodes[thumbs[i].graphic] then
      uncached = thumbs[i]
      break
    end
  end
  assert(uncached, "expected at least one excess visible GIF to stay uncached")

  local reverse = {}
  for i = 10, 1, -1 do
    reverse[#reverse + 1] = thumbs[i]
  end
  frame(200, reverse)
  frame(250, reverse)
  t.eq(nil, decodes[uncached.graphic])

  frame(300, { uncached })
  t.eq(1, decodes[uncached.graphic])
  local after_evict = 0
  for _, count in pairs(released) do
    after_evict = after_evict + count
  end
  t.eq(1, after_evict)
  local playing = frame(310, { uncached })
  t.eq(50, playing[uncached.graphic].delay)

  naive.image.on_visible {}
  naive.image.frames = orig_frames
end)

t.it("retries remaining visible animations after failed decodes free a slot", function(app)
  local images = require("naive.images")
  local orig_frames = naive.image.frames
  local orig_redraw = naive.ui.redraw
  local decodes, failed, failed_count, redraws = {}, {}, 0, 0
  naive.ui.redraw = function(...)
    redraws = redraws + 1
    return orig_redraw(...)
  end
  naive.image.frames = function(source)
    local key = source.graphic
    decodes[key] = (decodes[key] or 0) + 1
    if failed[key] or failed_count < 2 then
      if not failed[key] then
        failed[key] = true
        failed_count = failed_count + 1
      end
      return nil
    end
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

  local thumbs = {
    { graphic = "gif-01", width = 1, height = 1 },
    { graphic = "gif-02", width = 1, height = 1 },
    { graphic = "gif-03", width = 1, height = 1 },
  }

  local function pass(now)
    local results = {}
    action = function()
      local rows = {}
      for _, thumb in ipairs(thumbs) do
        local f, delay = images.animate(thumb, now)
        results[thumb.graphic] = { frame = f, delay = delay }
        rows[thumb.graphic] = { missing = false, animated = true }
      end
      naive.image.on_visible(rows)
    end
    app:feed("P")
    app:timers()
    app:timers()
    app:workers()
    return results
  end

  pass(100)
  t.eq(2, failed_count)
  assert(redraws >= 1, "expected failed animation decodes to trigger a redraw")

  local good
  for _, thumb in ipairs(thumbs) do
    if not failed[thumb.graphic] then
      good = thumb.graphic
    else
      t.eq(1, decodes[thumb.graphic])
    end
  end
  assert(good, "expected one animation to remain queued behind the two failed slots")
  t.eq(nil, decodes[good])

  redraws = 0
  pass(110)
  t.eq(1, decodes[good])

  local playing = pass(120)
  t.eq(50, playing[good].delay)
  for key in pairs(failed) do
    t.eq(1, decodes[key])
  end

  naive.image.on_visible {}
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
