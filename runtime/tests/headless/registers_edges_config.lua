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
local photo = {
  id = "photo",
  foldable = false,
  lines = { { id = "1", media = { width_px = 400, height_px = 100, max_rows = 20, alt = "ALT" } } },
}
local long = ("words "):rep(30)
edges:replace {
  { id = "text", lines = { { id = "1", text = "caption" } } },
  photo,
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

naive.scope("edges", { clear = true }):on(naive.registers.yank, function(event)
  yanks[#yanks + 1] = event
end)

function put_in_draft()
  naive.scope("put", { clear = true }):hook(naive.registers.put, function(event)
    if event.value then
      naive.sessions.set_draft(1, event.value.text, { undo = true })
    else
      event.cancelled = true
    end
  end)
end
