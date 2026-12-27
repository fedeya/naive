local ui, map = naive.ui, naive.keymap.set
yanks, puts, exports = {}, {}, 0

local owner = naive.resources.create {
  title = "Log",
  render = function(win)
    return ui.document { key = "log", buffer = win.primary, export_lines = raw_lines }
  end,
}
log = naive.buffers.get_or_create(owner, "log")

local function item(turn)
  local lines = {}
  for i, text in ipairs(turn.lines) do
    lines[i] = { id = tostring(i), text = text, style = turn.style }
  end
  return { id = turn.id, lines = lines, foldable = turn.foldable }
end

turns = {}
local items = {}
for i = 10, 12 do
  local id = tostring(i)
  turns[id] = { id = id, lines = { "ask " .. id, "answer " .. id }, version = 1, public = true }
  items[#items + 1] = item(turns[id])
end
log:replace(items)

function update(id)
  assert(log:patch(log.revision, { updated = { item(turns[id]) } }))
end

map({ "x", "o" }, "it", function(ctx)
  local turn = turns[ctx.cursor.item]
  local first, last = ctx.document:item_bounds(turn.id, ctx.count)
  local version = turn.version
  return ctx:range(first, last, "line", "inclusive", {
    validate = function(source)
      seen = source
      return turn.public and turn.version == version
    end,
    export = function(source)
      exports = exports + 1
      if broken == "nil" then
        return
      end
      if broken == "error" then
        error("export failed")
      end
      if broken == "patch" then
        update("12")
      end
      return ("<turn %s>\n%s\n</turn>"):format(turn.id, source.text)
    end,
  })
end, { buffer = log })
map({ "x", "o" }, "ip", function(ctx)
  local first, last = ctx.document:item_bounds(ctx.cursor.item, 1)
  return ctx:range(first, last, "line", "inclusive")
end, { buffer = log })
for keys, shape in pairs { ie = "line", ic = "character" } do
  map("o", keys, function(ctx)
    local first = ctx.document:item_bounds(ctx.cursor.item, 1)
    return ctx:range(first, ctx.document:next_item(ctx.cursor, 1), shape, "exclusive", {
      export = function(source)
        return #source.lines .. ":" .. source.text
      end,
    })
  end, { buffer = log })
end
map("n", "S", function(ctx)
  local first, last = ctx.document:item_bounds(ctx.cursor.item, 1)
  ctx.reader:select(ctx:range(first, last, "line", "inclusive", {
    export = function(source)
      return "selected " .. source.text
    end,
  }))
end, { buffer = log })
map("n", "Q", function(ctx)
  return ctx:operator(function(value)
    operated = value.text
  end, { default = "it" })
end, { buffer = log })
map("x", "T", function()
  local rows = ui.selection()
  picked = rows.text(rows.items)
end, { buffer = log })

naive.group("yank-history", { clear = true }):on("yank", function(event)
  yanks[#yanks + 1] = { event = event, value = naive.registers.get(event.register) }
end)
