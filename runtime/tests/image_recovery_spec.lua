local t = require("test")
local images = require("naive.images")

local pending, idle
naive.defer = function(ms, run)
  if ms == 0 then
    pending[#pending + 1] = run
  else
    t.eq(100, ms)
    idle = run
  end
end

local function finish()
  table.remove(pending, 1)()
end

t.it("repairs a measured file once, preserves its click target and stops on replacement", function()
  pending = {}
  local source = { path = "/work/chart.png", key = "measured" }
  local placeholder = { width = 40, height = 20, source = source }
  local image = { width = 40, height = 20, graphic = "pixels" }
  local calls, present, replaced = 0, false, false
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
  t.eq(image, images.resolve(placeholder))
  present = false
  local waiting = images.resolve(placeholder)
  t.eq("image:pixels", images.action(waiting))
  t.eq(source, images.resolve(image).source)
  t.eq(1, calls)
  t.eq(1, #pending)
  finish()
  t.eq(image, images.resolve(placeholder))
  t.eq(2, calls)
  idle()

  present, replaced = false, true
  images.resolve(image)
  finish()
  idle()
  for _ = 1, 5 do
    t.eq(image, images.resolve(placeholder))
  end
  t.eq(3, calls)
  t.eq(0, #pending)
end)

t.it("keeps occurrences distinct and stops when the working set exceeds cache capacity", function()
  pending = {}
  local resident, calls = nil, 0
  naive.image.cached = function(key)
    return resident == key, key ~= "gone"
  end
  naive.image.decode = function(input)
    resident = input.graphic
    calls = calls + 1
    return input
  end
  local a, b = { graphic = "same" }, { graphic = "same" }
  local items = { a, b, { graphic = "second" }, { graphic = "third" }, { graphic = "gone" } }
  local function layout()
    for _, image in ipairs(items) do
      assert(rawequal(image, images.resolve(image)))
    end
    assert(#pending <= 2)
  end
  layout()
  t.eq(0, calls)
  t.eq(2, #pending)
  for _ = 1, 3 do
    finish()
    layout()
  end
  t.eq(0, #pending)
  t.eq(3, calls)
  idle()
  images.resolve(a)
  t.eq(1, #pending)
end)

t.it("only reopens recovery after the last load has been idle for 100 ms", function()
  pending = {}
  local a, b = { graphic = "a" }, { graphic = "b" }
  local calls = 0
  -- Every decoded PNG is immediately evicted under pressure.
  naive.image.cached = function()
    return false, true
  end
  naive.image.decode = function(image)
    calls = calls + 1
    return image
  end

  images.resolve(a)
  finish() -- t = 0
  local first = idle
  images.resolve(b)
  finish() -- t = 95
  local last = idle
  first() -- t = 100, simulate delivery of a superseded timer
  for _ = 1, 256 do
    images.resolve(a)
    images.resolve(b)
  end
  t.eq(0, #pending)
  t.eq(2, calls)

  last() -- t = 195
  images.resolve(b)
  images.resolve(b)
  t.eq(1, #pending)
  finish()
  t.eq(3, calls)
  images.resolve(b)
  t.eq(0, #pending)
end)
