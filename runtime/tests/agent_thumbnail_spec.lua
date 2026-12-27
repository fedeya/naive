local t = require("test")

package.path = package.path .. ";" .. package.path:match("^(.*)/%?%.lua") .. "/../lua/?.lua"
local images = require("naive.backends.images")

t.it("preserves the supplied thumbnail tables and block positions across interleaved tool results", function()
  local a, b = {}, {}
  local first = images.tool(function(source)
    t.eq("first", source.base64)
    return a
  end)
  local other = images.tool(function(source)
    t.eq("second", source.base64)
    return b
  end)
  local left, right = {}, {}
  first(left, 2, "first")
  other(right, 1, "second")
  first(left, 4, "first")
  assert(rawequal(left.thumbnail, a) and rawequal(right.thumbnail, b))
  assert(rawequal(left.images[1].thumbnail, a))
  t.eq(2, left.thumbnail_index)
  t.eq(4, left.images[1].index)
  t.eq(1, right.thumbnail_index)
end)

t.it("passes the file and restored placeholder to the operation", function()
  local picture = {}
  local actual = images.file("plot.png", true, function(source)
    t.eq("plot.png", source.path)
    t.eq({ 128, 128, 128, 48 }, source.placeholder)
    return picture
  end)
  assert(rawequal(picture, actual))
end)
