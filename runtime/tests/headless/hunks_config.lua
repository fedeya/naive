local ui, map = naive.ui, naive.keymap.set
local resource = naive.resources.create {
  render = function(win)
    return ui.document { key = "hunks", buffer = win.primary }
  end,
}
hunks = naive.buffers.get_or_create(resource, "hunks")
local rows = {}
for _, id in ipairs { "a", "b", "c", "d", "e" } do
  rows[#rows + 1] = { id = id, lines = { { id = "text", text = id } } }
end
hunks:replace(rows)
local opts = { buffer = hunks }
local function range(ctx, count, export)
  local a, b = ctx.document:item_bounds(ctx.cursor.item, count)
  return ctx:range(a, b, "line", "inclusive", export and { export = export })
end
map({ "x", "o" }, "ih", function(ctx)
  return range(ctx, ctx.count)
end, opts)
map({ "x", "o" }, "iz", function(ctx)
  if ctx.mode == "x" then
    assert(ctx.anchor.item == "a")
  else
    assert(ctx.mode == "o" and ctx.operator == "y")
  end
  return range(ctx, ctx.count + 1)
end, opts)
map({ "x", "o" }, "ip", function(ctx)
  return range(ctx, 1, function(source)
    return "part " .. source.text
  end)
end, opts)
map("n", "z", "G", opts)
map("o", "z", function(ctx)
  return range(ctx, 1, function(source)
    return source.text .. "-" .. source.text
  end)
end, opts)
puts = {}
naive.scope("hunks"):hook(naive.registers.put, function(event)
  puts[#puts + 1] = { event.value.text, event.before, event.count }
end)
function check(text, name)
  local value = assert(naive.registers.get(name))
  assert(value.text == text, value.text)
end
