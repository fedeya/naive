local map = naive.keymap.set
map("x", "m", function(ctx)
  naive.g.snapshot = { text = ctx.text:sub(math.min(ctx.cursor, ctx.anchor), math.max(ctx.cursor, ctx.anchor)) }
end)
map("n", "m", function(ctx)
  return ctx:operator(function(value)
    naive.g.snapshot, naive.g.register = value, value.register
  end)
end)
map("o", "ix", function(ctx)
  local a, b = ctx.text:find("green", 1, true)
  return ctx:range(a, b, "character", "inclusive")
end)
map("n", "z", "w")
naive.scope("draft-paste"):hook(naive.registers.put, function(event)
  require("naive.defaults.registers").put(event.value, event.before, event.count)
end)
map("n", "<leader>A", function()
  require("naive.defaults.registers").put(naive.registers.get("a"), false, 1)
end)
map("n", "<leader>H", function()
  local buffer = naive.buffers.get_or_create(
    naive.resources.create {
      render = function(win)
        return naive.ui.document { key = "hunks", buffer = win.primary }
      end,
    },
    "hunks"
  )
  local items = {}
  for i, text in ipairs { "one", "two", "three" } do
    items[i] = { id = text, lines = { { id = "body", text = text } } }
  end
  buffer:replace(items)
  map({ "o", "x" }, "ih", function(ctx)
    local a, b = ctx.document:item_bounds(ctx.cursor.item, ctx.count)
    return ctx:range(a, b, "line", "inclusive")
  end, { buffer = buffer })
  map("n", "q", function()
    naive.windows.close()
  end, { buffer = buffer })
  naive.windows.open(buffer, { split = "right" })
end)
require("naive.objects").object("if", function(turns)
  return "Failure: " .. turns[1].prompt
end)
map("n", "M", function(ctx)
  return ctx:operator(function(value)
    local name = naive.ui.input("Label")
    naive.g.result = name .. " " .. value.text
  end)
end)
