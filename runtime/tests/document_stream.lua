local ui = naive.ui
local resource = naive.resources.create { render = function() end }
local b = naive.buffers.get_or_create(resource, "log")
local function item(i)
  local lines = {}
  for n = 1, 5 do
    lines[n] = { id = tostring(n), text = "Entry 界 " .. i .. " line " .. n }
  end
  return { id = tostring(i), lines = lines }
end
local items = {}
for i = 1, 4000 do
  items[i] = item(i)
end
b:replace(items)
local jump = { item = "2000" }
renders = 0
ui.root(function()
  renders = renders + 1
  return ui.row {
    ui.document { key = "tail", buffer = b, width = 80, follow = true },
    ui.document { key = "read", buffer = b, width = 43, follow = false, navigate = jump },
  }
end)

local step = 0
local saved
local function position(p)
  return table.concat({ p.item, p.line, p.byte }, "/")
end
local function check(ctx)
  assert(ctx.cursor.item == "2000" and ctx.anchor.item == "2000" and ctx.shape == "character")
  assert(not ctx.reader:follow())
  local snapshot = table.concat({ position(ctx.cursor), position(ctx.anchor), position(ctx.top) }, " ")
  saved = saved or snapshot
  assert(snapshot == saved, snapshot .. " vs " .. saved)
end
naive.keymap.set("x", "Z", function(ctx)
  check(ctx)
  step = step + 1
  local ops
  if step <= 50 then
    local last = items[4000].lines[5]
    last.text = last.text .. "12345"
    ops = { updated = { items[4000] } }
  else
    ops = { inserted = {} }
    for n = 1, 50 do
      ops.inserted[n] = { index = n, item = item(-n) }
    end
  end
  assert(b:patch(step, ops) == step + 1)
end, { buffer = b })
naive.keymap.set("x", "X", function(ctx)
  check(ctx)
  assert(step == 51 and b.revision == 52)
  assert(not b:patch(1, { removed = { "2000" } }))
  assert(not pcall(b.patch, b, 52, { removed = { "2000", "missing" } }))
  assert(b.revision == 52)
  verified = true
end, { buffer = b })
