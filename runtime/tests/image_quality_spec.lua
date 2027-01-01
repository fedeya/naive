local t = require("test")
naive.defaults.setup()
local viewer = require("naive.images")
local ui = naive.ui
local render, resume
local cell = { width = 10, height = 20 }
local function frame(width, text)
  local ctx = { width = width or 100, height = 32 }
  if not text then
    ctx.cell = cell
  end
  local view = render(ctx).view
  for _, name in ipairs({ "status", "footer" }) do
    local label = ""
    for _, span in ipairs(view[name]) do label = label .. span.text end
    view[name] = label
  end
  return view
end

local float = ui.float
ui.float = function(spec)
  render = spec.render
  frame()
  spec.keys.n.T = function()
    resume()
  end
  float(spec)
end
naive.sleep = function()
  naive.task.wait(function(done)
    resume = done
  end)
end
local available = {}
local function thumbnail(name)
  return { width = 4000, height = 3000, graphic = name }
end
naive.image.original = function(preview)
  naive.sleep()
  if preview.graphic == "missing" then
    return nil
  end
  local result = thumbnail { release = function() end }
  available[result] = preview.graphic == "full" and 4000 or 2400
  return result
end
naive.image.resolution = function(image)
  local w = available[image]
  if w then
    return w, w * 3 // 4
  end
end
local preview = thumbnail("missing")
naive.keymap.set("n", "P", function()
  viewer.show({ thumbnail("limited"), preview, thumbnail("full") }, 1)
end)

t.it("reports bounded pixels only after loading and keeps zoom relative to the file", function(app)
  app:feed("P")
  app:feed("T")
  t.eq(" 4000×3000 · 20% ", frame().status)
  assert(not frame().footer:find("Reduced"))
  assert(not frame().footer:find("Samples"))
  app:feed("1")
  app:feed("T")
  local view = frame()
  t.eq(" 4000×3000 · 100% ", view.status)
  t.eq(1, view[1].zoom)
  assert(view.footer:find("Reduced to 2400×1800"))
  t.eq(" Reduced to 2400×1800   Esc ", frame(30).footer)
  t.eq(" Reduced   Esc ", frame(20).footer)
  t.eq(" Low   Esc ", frame(13).footer)
  t.eq(" ← → browse   Esc close ", frame(100, true).footer)
  app:feed("q")
end)

t.it("follows the visible fallback after a stale result and clears the label on browse", function(app)
  available[preview] = 1440
  app:feed("P")
  app:feed("T")
  app:feed("l")
  app:feed("T")
  assert(not frame().footer:find("Reduced"))
  app:feed("T")
  assert(frame().footer:find("Reduced to 1440×1080"))
  available[preview] = nil
  t.eq(" Samples only   Esc close ", frame(30).footer)
  t.eq(" Samples   Esc ", frame(20).footer)
  app:feed("l")
  assert(not frame().footer:find("Samples"))
  app:feed("T")
  app:feed("T")
  assert(not frame().footer:find("Reduced"))
  assert(not frame().footer:find("Samples"))
  app:feed("<Esc>")
end)
