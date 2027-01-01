local t = require("test")
local viewer = require("naive.images")
local ui = naive.ui
local first = { width = 1, height = 2, graphic = "first" }
local second = { width = 2, height = 2, graphic = "second" }
local images = { first, second }
local tick, admit, shared
local started, cancelled, decoded, released = {}, 0, 0, 0

local float = ui.float
local render
ui.float = function(spec)
  render = spec.render
  spec.render { width = 100, height = 30, cell = { width = 9, height = 18 } }
  spec.keys.n.T = function()
    tick()
  end
  spec.keys.n.A = function()
    admit()
  end
  float(spec)
end
local function label(line)
  local parts = {}
  for i, span in ipairs(line) do parts[i] = span.text end
  return table.concat(parts)
end
naive.keymap.set("n", "P", function()
  viewer.show(images, 1)
end)
naive.keymap.set("n", "A", function()
  admit()
end)
naive.keymap.set("n", "S", function()
  shared()
end)
naive.sleep = function()
  naive.task.wait(function(done)
    tick = done
  end)
end
naive.image.original = function(preview)
  table.insert(started, preview.graphic)
  naive.task.wait(function(done)
    admit = done
    return function()
      cancelled = cancelled + 1
    end
  end)
  decoded = decoded + 1
  return { graphic = {
    release = function()
      released = released + 1
    end,
  } }
end

for _, key in ipairs { "q", "<Esc>", "external" } do
  t.it("cancels the active original on " .. key .. " after browsing and can reopen", function(app)
    app:feed("P")
    app:feed("T")
    app:feed("l")
    t.eq({ "first" }, started)
    if key == "external" then
      app:close()
    else
      app:feed(key)
    end
    t.eq(1, cancelled)
    app:feed("A")
    t.eq(0, decoded)

    app:feed("P")
    app:feed("T")
    app:feed("A")
    app:feed("l")
    app:feed("T")
    t.eq({ "first", "first", "second" }, started)
    t.eq(1, released)
    app:feed("A")
    app:feed("q")
    t.eq(2, decoded)
    t.eq(2, released)
  end)
end

t.it("leaves shared thumbnail work alive when closing the viewer", function(app)
  local placeholder = { width = 1, height = 2, source = { key = "shared" } }
  images = { placeholder }
  naive.defer = function(_, run)
    shared = run
  end
  naive.image.decode = function()
    return first
  end
  app:feed("P")
  app:feed("T")
  app:feed("q")
  app:feed("S")
  t.eq(first, viewer.resolve(placeholder))
  t.eq({}, started)
end)

t.it("stays in fit when zooming in cannot enlarge an icon", function(app)
  images = { { width = 1, height = 1 } }
  app:feed("P")
  local ctx = { width = 122, height = 42, cell = { width = 20, height = 40 } }
  for _, height in ipairs { 42, 27 } do
    ctx.height = height
    local frame = render(ctx).view
    t.eq((" 1×1 · %d%% "):format((height - 2) * 4000), label(frame.status))
    app:feed("+")
    t.eq(nil, render(ctx).view[1].zoom)
    frame[1].on_scroll(-1, { x = 60, y = 12, width = 120, height = height - 2 })
    t.eq(nil, render(ctx).view[1].zoom)
  end
  app:feed("-")
  assert(render(ctx).view[1].zoom < 1000)
end)

t.it("restores manual zoom and its center after a text frame", function(app)
  images = { { width = 4000, height = 2000 }, second }
  app:feed("P")
  local ctx = { width = 122, height = 42, cell = { width = 10, height = 24 } }
  render(ctx)
  app:feed("1")
  render(ctx).view[1].on_drag(-10, 5)
  local before = render(ctx).view[1]
  t.eq(1, before.zoom)
  assert(before.x > 0.5 and before.y < 0.5)

  local text = render { width = 122, height = 42 }
  t.eq(nil, text.view[1].zoom)
  t.eq(" 4000×2000 ", label(text.view.status))
  t.eq(" ← → browse   Esc close ", label(text.view.footer))
  text.view[1].on_drag(3, 4)
  text.view[1].on_scroll(-1)
  for _, key in ipairs { "j", "k", "+", "-", "0", "1", "2" } do app:feed(key) end
  local after = render(ctx).view[1]
  t.eq({ before.zoom, before.x, before.y }, { after.zoom, after.x, after.y })
end)

t.it("continues loading the selected image when browsing during cold recovery", function(app)
  local orig_cached = naive.image.cached
  local orig_decode = naive.image.decode
  local orig_frames = naive.image.frames
  local cached_keys, frames_calls = {}, {}
  local first_cold = { width = 1, height = 2, graphic = "cold-1" }
  local second_cold = { width = 2, height = 2, graphic = "cold-2" }
  viewer.resolve(first_cold, { path = "/work/cold-1.gif" })
  viewer.resolve(second_cold, { path = "/work/cold-2.gif" })
  images = { first_cold, second_cold }

  naive.image.cached = function(key)
    return cached_keys[key] == true, false
  end
  naive.image.decode = function(source)
    if type(source) == "table" and source.path == "/work/cold-1.gif" then
      naive.task.wait(function(done)
        admit = done
      end)
      cached_keys["cold-1"] = true
      return first_cold
    end
    if type(source) == "table" and source.path == "/work/cold-2.gif" then
      cached_keys["cold-2"] = true
      return second_cold
    end
  end
  naive.image.frames = function(source)
    frames_calls[source.graphic] = (frames_calls[source.graphic] or 0) + 1
    if source.graphic == "cold-2" then
      return {
        width = 2,
        height = 2,
        loops = 0,
        frames = {
          { width = 2, height = 2, columns = 1, rows = 1, rgba = "AAAA/w==", delay_ms = 50 },
          { width = 2, height = 2, columns = 1, rows = 1, rgba = "////AA==", delay_ms = 50 },
        },
        release = function() end,
      }
    end
    return nil
  end

  app:feed("P")
  app:feed("T")
  app:feed("l")
  app:feed("A")

  t.eq(nil, frames_calls["cold-1"])
  t.eq(1, frames_calls["cold-2"])

  app:feed("q")
  naive.image.cached = orig_cached
  naive.image.decode = orig_decode
  naive.image.frames = orig_frames
end)
