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
  naive.image.on_missing({})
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
  naive.image.on_missing({ pixels = true })
  t.eq(1, calls)
  t.eq(1, #pending)
  finish()
  t.eq(image, images.resolve(placeholder))
  t.eq(2, calls)
  t.eq(1, invalidations)

  present, replaced = false, true
  naive.image.on_missing({})
  naive.image.on_missing({ pixels = true })
  finish()
  for _ = 1, 5 do
    naive.image.on_missing({ pixels = true })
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
  naive.image.on_missing({ ["1"] = true })
  naive.image.on_missing({})
  finish()
  t.eq(0, calls)
  naive.image.on_missing({ ["129"] = true })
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
    for _, key in ipairs({ "same", "same", "second", "third", "gone" }) do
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
  naive.image.on_missing({})
  layout()
  t.eq(2, #pending)
  finish()
  finish()
  t.eq(5, calls)
end)
