local t = require("test")
local images = require("naive.images")

local pending
naive.defer = function(ms, run)
  t.eq(0, ms)
  pending[#pending + 1] = run
end

local function finish()
  table.remove(pending, 1)()
end

local function reset()
  pending = {}
  naive.image.on_visible {}
end

local function missing_row(missing)
  return { missing = missing, animated = false }
end

t.it("repairs a visible measured file without relayout and stops on replacement", function()
  reset()
  local source = { path = "/work/chart.png", key = "measured" }
  local placeholder = { width = 40, height = 20, source = source }
  local image = { width = 40, height = 20, graphic = "pixels" }
  local calls, present, replaced, invalidations = 0, false, false, 0
  naive.transcript.invalidate = function()
    invalidations = invalidations + 1
  end
  naive.image.cached = function(key)
    t.eq(image.graphic, key)
    return present, false
  end
  naive.image.decode = function(input)
    t.eq(source, input)
    calls = calls + 1
    if replaced then
      return nil
    end
    present = true
    return image
  end

  t.eq(placeholder, images.resolve(placeholder))
  finish()
  t.eq(1, invalidations)
  t.eq(image, images.resolve(placeholder))
  present = false
  t.eq("image:pixels", images.action(images.resolve(placeholder)))
  t.eq(image, images.resolve(image))
  t.eq(0, #pending)
  naive.image.on_visible { pixels = missing_row(true) }
  t.eq(1, calls)
  t.eq(1, #pending)
  finish()
  t.eq(image, images.resolve(placeholder))
  t.eq(2, calls)
  t.eq(1, invalidations)

  present, replaced = false, true
  naive.image.on_visible {}
  naive.image.on_visible { pixels = missing_row(true) }
  finish()
  for _ = 1, 5 do
    naive.image.on_visible { pixels = missing_row(true) }
    t.eq(image, images.resolve(placeholder))
  end
  t.eq(3, calls)
  t.eq(0, #pending)
  t.eq(1, invalidations)
end)

t.it("does not decode offscreen rows or invalidate the transcript under pressure", function()
  reset()
  local calls = 0
  naive.image.cached = function()
    return false, true
  end
  naive.image.decode = function(input)
    calls = calls + 1
    return input
  end
  naive.transcript.invalidate = function()
    error("repair must not change layout")
  end
  for i = 1, 129 do
    local item = { graphic = tostring(i) }
    assert(rawequal(item, images.resolve(item)))
  end
  t.eq(0, #pending)
  naive.image.on_visible { ["1"] = missing_row(true) }
  naive.image.on_visible {}
  finish()
  t.eq(0, calls)
  naive.image.on_visible { ["129"] = missing_row(true) }
  finish()
  t.eq(1, calls)
end)

t.it("retries only after leaving the viewport when visible pixels exceed cache capacity", function()
  reset()
  local resident, calls = nil, 0
  naive.image.cached = function(key)
    return resident == key, key ~= "gone"
  end
  naive.image.decode = function(input)
    resident = input.graphic
    calls = calls + 1
    return input
  end
  local function layout()
    local rows = {}
    for _, key in ipairs { "same", "same", "second", "third", "gone" } do
      rows[key] = missing_row(resident ~= key)
    end
    naive.image.on_visible(rows)
    assert(#pending <= 2)
  end
  layout()
  t.eq(0, calls)
  t.eq(2, #pending)
  for _ = 1, 3 do
    finish()
    layout()
  end
  for _ = 1, 256 do
    layout()
  end
  t.eq(0, #pending)
  t.eq(3, calls)
  naive.image.on_visible {}
  layout()
  t.eq(2, #pending)
  finish()
  finish()
  t.eq(5, calls)
end)

t.it("repairs persisted image and video graphics from fallback sources without relayout", function()
  reset()
  local video = require("naive.video")
  local orig_frame = video.frame
  local cached_keys, frame_calls, invalidations = {}, {}, 0
  naive.transcript.invalidate = function()
    invalidations = invalidations + 1
  end
  naive.image.cached = function(key)
    return cached_keys[key] == true, false
  end
  naive.image.decode = function(input)
    if type(input) == "table" and input.path == "/work/shot.png" then
      cached_keys["persisted-img"] = true
      return { width = 40, height = 20, graphic = "persisted-img" }
    end
    if type(input) == "table" and input.path == "/work/err1.png" then error("decode failed 1") end
    if type(input) == "table" and input.path == "/work/err2.png" then error("decode failed 2") end
    if input == "video-frame" then
      cached_keys["persisted-vid"] = true
      return { width = 640, height = 360, graphic = "persisted-vid" }
    end
    if input == "restored-frame" then
      cached_keys["restored-vid"] = true
      return { width = 640, height = 360, graphic = "restored-vid" }
    end
  end
  video.frame = function(path, key)
    frame_calls[#frame_calls + 1] = { path = path, key = key }
    if path == "/work/clip.mp4" then return "video-frame" end
    if path == "/work/restored.mp4" then return "restored-frame" end
  end

  local err1 = { width = 10, height = 10, graphic = "err-1" }
  local err2 = { width = 10, height = 10, graphic = "err-2" }
  local img = { width = 40, height = 20, graphic = "persisted-img" }
  local vid = { width = 640, height = 360, graphic = "persisted-vid" }
  images.resolve(err1, { path = "/work/err1.png" })
  images.resolve(err2, { path = "/work/err2.png" })
  assert(rawequal(img, images.resolve(img, { path = "/work/shot.png" })))
  assert(rawequal(vid, images.resolve(vid, { path = "/work/clip.mp4", video = true })))

  naive.image.on_visible {
    ["err-1"] = missing_row(true),
    ["err-2"] = missing_row(true),
    ["persisted-img"] = missing_row(true),
  }
  while #pending > 0 do
    finish()
    naive.image.on_visible {
      ["err-1"] = missing_row(true),
      ["err-2"] = missing_row(true),
      ["persisted-img"] = missing_row(true),
    }
  end
  t.eq(true, cached_keys["persisted-img"])
  t.eq(0, invalidations)

  naive.image.on_visible { ["persisted-vid"] = missing_row(true) }
  t.eq(1, #pending)
  finish()
  t.eq({ { path = "/work/clip.mp4", key = nil } }, frame_calls)
  t.eq(true, cached_keys["persisted-vid"])
  t.eq(0, invalidations)

  local restored_source = { path = "/work/restored.mp4", key = "video:1:2:/work/restored.mp4", video = true }
  local placeholder = { width = 640, height = 360, source = restored_source }
  t.eq(placeholder, images.resolve(placeholder))
  finish()
  t.eq("restored-vid", images.resolve(placeholder).graphic)
  cached_keys["restored-vid"] = false
  naive.image.on_visible {}
  naive.image.on_visible { ["restored-vid"] = missing_row(true) }
  t.eq(1, #pending)
  finish()
  t.eq(true, cached_keys["restored-vid"])

  video.frame = orig_frame
end)
