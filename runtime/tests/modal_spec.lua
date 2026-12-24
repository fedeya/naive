local t = require("test")
local modal = require("naive.modal")

local function hunks()
  local rows = { "a", "b", "c", "d", "e" }
  local cursor, anchor = 1, nil
  local function read(a, b)
    return { kind = "hunk", text = table.concat(rows, " ", a, b), first = a, last = b }
  end
  local puts = {}
  local view = modal.new {
    position = function() return cursor, anchor, #rows end,
    select = function(i, from) cursor, anchor = i, from end,
    objects = { ih = read },
    read = read,
    put = function(value, before, count)
      puts[#puts + 1] = { value.text, before, count }
    end,
  }
  local function feed(keys)
    for key in keys:gmatch(".") do assert(view:feed(key), key) end
  end
  return view, feed, puts
end

t.it("uses the shared grammar on a Lua list with no native bindings", function()
  local view, feed, puts = hunks()
  feed('v2joj"ay')
  t.eq("b c", modal.get("a").text)
  feed("2y2ih")
  t.eq("b c d e", modal.get().text)
  feed("y2j")
  t.eq("b c d", modal.get().text)
  feed('G"a2P.')
  t.eq(2, #puts)
  t.eq("b c", puts[2][1])
  t.eq(true, puts[2][2])
  t.eq(2, puts[2][3])
  feed("vg")
  view:feed("<Esc>")
  feed("ky")
  t.eq("d e", modal.get().text)
end)

t.it("keeps prefixes on their originating views and shares completed snapshots", function()
  local a, feed = hunks()
  local b, other, puts = hunks()
  feed('"cy')
  other("Gyy")
  t.eq("e", modal.get().text)
  feed("ih")
  other('"cp')
  t.eq("a", puts[1][1])
  assert(not b:feed("?"))
  feed("y")
  assert(a:feed("?"))
  feed("2yy")
  t.eq("a b", modal.get().text)
end)

naive.keymap.set({ "x", "o" }, "iz", function(ctx)
  assert(ctx.scope == "list")
  if ctx.mode == "x" then assert(ctx.anchor == 1) end
  return ctx.cursor, math.min(ctx.size, ctx.cursor + ctx.count)
end)

t.it("exposes the pending mode and composes a mapped range on a plugin view", function()
  local view, feed = hunks()
  t.eq("n", view:mode())
  feed('"b2y2i')
  t.eq("o", view:mode())
  feed("z")
  t.eq("a b c d e", modal.get("b").text)
  t.eq("n", view:mode())
  feed("vji")
  t.eq("x", view:mode())
  feed("zy")
  t.eq("b c", modal.get().text)
  feed("yi")
  view:feed("<Esc>")
  t.eq("n", view:mode())
end)

t.it("keeps default units, named objects and motions independent", function()
  local cursor = 1
  local view = modal.new {
    position = function() return cursor, nil, 3 end,
    select = function(i) cursor = i end,
    motions = { z = function() return 3 end },
    objects = {
      z = function(a, b) return { kind = "row", text = a .. "-" .. b } end,
      unit = function() error("the doubled operator uses the default reader") end,
    },
    read = function() return { kind = "row", text = "default" } end,
  }
  view:feed("y")
  view:feed("z")
  t.eq("1-1", modal.get().text)
  view:feed("z")
  t.eq(3, cursor)
  view:feed("y")
  view:feed("y")
  t.eq("default", modal.get().text)
end)

t.it("keeps named Visual objects separate across windows of one adapter", function()
  local id, anchors = 1, {}
  local view = modal.new {
    position = function() return 1, anchors[id], 1, id end,
    select = function(_, anchor) anchors[id] = anchor end,
    read = function() return { kind = "row", text = "whole" } end,
    objects = {
      ip = function() return { kind = "part", text = "part" } end,
    },
  }
  local function feed(keys)
    for key in keys:gmatch(".") do assert(view:feed(key)) end
  end
  feed("vip")
  id = 2
  feed("vy")
  t.eq("whole", modal.get().text)
  id = 1
  feed("y")
  t.eq("part", modal.get().text)
  feed("vip")
  view:feed("<Esc>")
  feed("vy")
  t.eq("whole", modal.get().text)
end)
