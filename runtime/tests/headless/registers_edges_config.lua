local ui, map = naive.ui, naive.keymap.set
yanks, verdict, result = {}, true, nil

local owner = naive.resources.create {
  title = "Edges",
  render = function(win)
    if probe then
      probe = false
      stored, reason = pcall(naive.registers.set, { text = "from render" })
    end
    return ui.document { key = "edges", buffer = win.primary }
  end,
}
edges = naive.buffers.get_or_create(owner, "edges")
local strips = { id = "photo", foldable = false, lines = {} }
for i = 1, 6 do
  strips.lines[i] = { id = tostring(i), text = "" }
end
strips.line_limit = function(width)
  return width > 50 and 6 or 3
end
local long = ("words "):rep(30)
edges:replace {
  { id = "text", lines = { { id = "1", text = "caption" } } },
  strips,
  { id = "after", lines = { { id = "1", text = "after" } } },
  {
    id = "log",
    folded = true,
    preview = ui.span("…"),
    lines = { { id = "1", text = long }, { id = "2", text = "hidden" } },
  },
  { id = "end", lines = { { id = "1", text = "end" } } },
}

map({ "x", "o" }, "it", function(ctx)
  local first, last = ctx.document:item_bounds(ctx.cursor.item, ctx.cursor.item == "text" and 2 or 1)
  return ctx:range(first, last, shape or "line", "inclusive", {
    validate = function()
      return verdict
    end,
    export = function(source)
      return result or "<" .. source.text .. ">"
    end,
  })
end, { buffer = edges })
map("n", "X", function(ctx)
  at = ctx.cursor.item
end, { buffer = edges })
map("n", "Z", "yypj", { buffer = edges })
map("n", "W", '"zpj', { buffer = edges })

naive.group("edges", { clear = true }):on("yank", function(event)
  yanks[#yanks + 1] = event
end)
