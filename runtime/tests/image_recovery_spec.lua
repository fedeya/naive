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
  naive.image.on_missing {}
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
  naive.image.on_missing { pixels = true }
  t.eq(1, calls)
  t.eq(1, #pending)
  finish()
  t.eq(image, images.resolve(placeholder))
  t.eq(2, calls)
  t.eq(1, invalidations)

  present, replaced = false, true
  naive.image.on_missing {}
  naive.image.on_missing { pixels = true }
  finish()
  for _ = 1, 5 do
    naive.image.on_missing { pixels = true }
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
  naive.image.on_missing { ["1"] = true }
  naive.image.on_missing {}
  finish()
  t.eq(0, calls)
  naive.image.on_missing { ["129"] = true }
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
      rows[key] = resident ~= key
    end
    naive.image.on_missing(rows)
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
  naive.image.on_missing {}
  layout()
  t.eq(2, #pending)
  finish()
  finish()
  t.eq(5, calls)
end)

t.it("repairs persisted image and video graphics from fallback sources and tracks changed hashes", function()
  reset()
  local video = require("naive.video")
  local orig_frame = video.frame
  local cached_keys, decode_calls, frame_calls, invalidations = {}, {}, {}, 0
  naive.transcript.invalidate = function()
    invalidations = invalidations + 1
  end
  naive.image.cached = function(key)
    return cached_keys[key] == true, false
  end
  naive.image.decode = function(input)
    decode_calls[#decode_calls + 1] = input
    if type(input) == "table" and input.path == "/work/shot.png" then
      cached_keys["persisted-img"] = true
      return { width = 40, height = 20, graphic = "persisted-img" }
    end
    if input == "video-frame-v1" then
      cached_keys["persisted-vid-new"] = true
      return { width = 640, height = 360, graphic = "persisted-vid-new" }
    end
    if input == "restored-frame" then
      cached_keys["restored-vid"] = true
      return { width = 640, height = 360, graphic = "restored-vid" }
    end
  end
  video.frame = function(path, key)
    frame_calls[#frame_calls + 1] = { path = path, key = key }
    if path == "/work/clip.mp4" then return "video-frame-v1" end
    if path == "/work/restored.mp4" then return "restored-frame" end
  end

  local img = { width = 40, height = 20, graphic = "persisted-img" }
  local vid = { width = 640, height = 360, graphic = "persisted-vid-old" }
  assert(rawequal(img, images.resolve(img, { path = "/work/shot.png" })))
  assert(rawequal(vid, images.resolve(vid, { path = "/work/clip.mp4", video = true })))

  naive.image.on_missing { ["persisted-img"] = true }
  t.eq(1, #pending)
  finish()
  t.eq(true, cached_keys["persisted-img"])
  t.eq(0, invalidations)
  assert(rawequal(img, images.resolve(img, { path = "/work/shot.png" })))

  naive.image.on_missing { ["persisted-vid-old"] = true }
  t.eq(1, #pending)
  finish()
  t.eq({ { path = "/work/clip.mp4", key = nil } }, frame_calls)
  t.eq(1, invalidations)
  local updated = images.resolve(vid, { path = "/work/clip.mp4", video = true })
  t.eq("persisted-vid-new", updated.graphic)
  t.eq("image:persisted-vid-new", images.action(updated))

  local restored_source = { path = "/work/restored.mp4", key = "video:1:2:/work/restored.mp4", video = true }
  local placeholder = { width = 640, height = 360, source = restored_source }
  t.eq(placeholder, images.resolve(placeholder))
  finish()
  t.eq("restored-vid", images.resolve(placeholder).graphic)
  cached_keys["restored-vid"] = false
  naive.image.on_missing {}
  naive.image.on_missing { ["restored-vid"] = true }
  t.eq(1, #pending)
  finish()
  t.eq(true, cached_keys["restored-vid"])

  video.frame = orig_frame
end)

t.it("recovers after decode errors, separates colliding hashes, and keeps evicted replacements repairable", function()
  reset()
  local cached_keys, outcomes, invalidations = {}, {}, 0
  naive.transcript.invalidate = function()
    invalidations = invalidations + 1
  end
  naive.image.cached = function(key)
    return cached_keys[key] == true, false
  end
  naive.image.decode = function(input)
    local fn = type(input) == "table" and outcomes[input.path]
    if fn then return fn(input) end
  end

  local boom1 = { width = 10, height = 10, graphic = "err-1" }
  local boom2 = { width = 10, height = 10, graphic = "err-2" }
  local ok3 = { width = 10, height = 10, graphic = "ok-3" }
  outcomes["/work/err1.png"] = function() error("decode failed 1") end
  outcomes["/work/err2.png"] = function() error("decode failed 2") end
  outcomes["/work/ok3.png"] = function()
    cached_keys["ok-3"] = true
    return ok3
  end
  images.resolve(boom1, { path = "/work/err1.png" })
  images.resolve(boom2, { path = "/work/err2.png" })
  images.resolve(ok3, { path = "/work/ok3.png" })
  naive.image.on_missing { ["err-1"] = true, ["err-2"] = true, ["ok-3"] = true }
  while #pending > 0 do
    finish()
    naive.image.on_missing { ["err-1"] = true, ["err-2"] = true, ["ok-3"] = true }
  end
  t.eq(true, cached_keys["ok-3"])

  local thumb_a = { width = 20, height = 10, graphic = "shared-old" }
  local thumb_b = { width = 20, height = 10, graphic = "shared-old" }
  local src_a, src_b = { path = "/work/a.png" }, { path = "/work/b.png" }
  outcomes["/work/a.png"] = function()
    cached_keys["hash-a"] = true
    return { width = 20, height = 10, graphic = "hash-a" }
  end
  outcomes["/work/b.png"] = function()
    cached_keys["hash-b"] = true
    return { width = 20, height = 10, graphic = "hash-b" }
  end
  images.resolve(thumb_a, src_a)
  images.resolve(thumb_b, src_b)
  naive.image.on_missing {}
  naive.image.on_missing { ["shared-old"] = true }
  t.eq(1, #pending)
  finish()
  t.eq("hash-a", images.resolve(thumb_a, src_a).graphic)
  t.eq("hash-b", images.resolve(thumb_b, src_b).graphic)

  local thumbs, srcs = {}, {}
  for i = 1, 257 do
    local old_key = "evict-old-" .. i
    local new_key = "evict-new-" .. i
    local path = "/work/evict-" .. i .. ".png"
    thumbs[i] = { width = 10, height = 10, graphic = old_key }
    srcs[i] = { path = path }
    outcomes[path] = function()
      cached_keys[new_key] = true
      return { width = 10, height = 10, graphic = new_key }
    end
    images.resolve(thumbs[i], srcs[i])
    naive.image.on_missing { [old_key] = true }
    finish()
  end
  local second = images.resolve(thumbs[2], srcs[2])
  t.eq("evict-new-2", second.graphic)
  cached_keys["evict-new-2"] = false
  naive.image.on_missing {}
  naive.image.on_missing { ["evict-new-2"] = true }
  t.eq(1, #pending)
  finish()
  t.eq(true, cached_keys["evict-new-2"])

  local chain_thumb = { width = 20, height = 10, graphic = "chain-a" }
  local chain_src = { path = "/work/chain.png" }
  local chain_stage = 1
  outcomes["/work/chain.png"] = function()
    if chain_stage == 1 then
      cached_keys["chain-b"] = true
      return { width = 40, height = 20, graphic = "chain-b" }
    elseif chain_stage == 2 then
      cached_keys["chain-c"] = true
      return { width = 80, height = 40, graphic = "chain-c" }
    end
    cached_keys["chain-b"] = true
    return { width = 40, height = 20, graphic = "chain-b" }
  end
  images.resolve(chain_thumb, chain_src)
  naive.image.on_missing {}
  naive.image.on_missing { ["chain-a"] = true }
  finish()
  t.eq("chain-b", images.resolve(chain_thumb, chain_src).graphic)
  chain_stage = 2
  cached_keys["chain-b"] = false
  naive.image.on_missing {}
  naive.image.on_missing { ["chain-b"] = true }
  finish()
  local final = images.resolve(chain_thumb, chain_src)
  t.eq("chain-c", final.graphic)
  t.eq(80, final.width)
  chain_stage = 3
  cached_keys["chain-c"] = false
  naive.image.on_missing {}
  naive.image.on_missing { ["chain-c"] = true }
  finish()
  local reverted = images.resolve(chain_thumb, chain_src)
  t.eq("chain-b", reverted.graphic)
  t.eq(40, reverted.width)

  local sourceless = { width = 20, height = 10, graphic = "chain-a" }
  t.eq("chain-a", images.resolve(sourceless).graphic)
end)

t.it("collects unrendered image sources for :images and adopts changed hashes", function()
  reset()
  local orig_win_session = naive.windows.session
  local orig_turns = naive.sessions.turns
  local orig_list = naive.sessions.list
  local orig_show = images.show
  local opened_images, opened_index, opened_sources
  naive.windows.session = function() return 4 end
  naive.sessions.list = function(filter)
    t.eq(4, filter.id)
    return { { id = 4, cwd = "/work/unrendered" } }
  end
  naive.sessions.turns = function()
    return { {
      items = { {
        kind = "message",
        text = "![Pic](photo.png)",
        data = { images = { {
          offset = 17, path = "/work/unrendered/photo.png",
          thumbnail = { width = 32, height = 16, graphic = "unrendered-old" },
        } } },
      } },
    } }
  end
  images.show = function(list, idx, srcs)
    opened_images, opened_index, opened_sources = list, idx, srcs
  end
  images.open()
  t.eq(1, opened_index)
  t.eq("unrendered-old", opened_images[1].graphic)
  t.eq({ path = "/work/unrendered/photo.png" }, opened_sources[1])

  local orig_notify = naive.notify
  local notices = {}
  naive.notify = function(msg) notices[#notices + 1] = msg end
  opened_index = nil
  images.open("absent")
  t.eq(nil, opened_index)
  t.eq("Image unavailable", notices[1])
  images.open("unrendered-old", "file:/work/unrendered/other.png")
  t.eq(nil, opened_index)
  t.eq("Image unavailable", notices[2])

  naive.sessions.turns = function()
    return { {
      items = {
        {
          kind = "message",
          text = "![Pic](photo.png)",
          data = { images = { {
            offset = 17, path = "/work/unrendered/photo.png",
            thumbnail = { width = 32, height = 16, graphic = "shared-cold" },
          } } },
        },
        {
          kind = "tool",
          status = "completed",
          data = { thumbnail = { width = 3, height = 4, graphic = "shared-cold" } },
        },
      },
    } }
  end
  images.open("shared-cold")
  t.eq(2, opened_index)
  images.open("shared-cold", "file:/work/unrendered/photo.png")
  t.eq(1, opened_index)

  naive.notify = orig_notify
  naive.windows.session = orig_win_session
  naive.sessions.turns = orig_turns
  naive.sessions.list = orig_list
  images.show = orig_show
end)
