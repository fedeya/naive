local t = require("test")
local panes = require("naive.panes")

local function window(key)
  local resource = naive.resources.create {
    render = function()
      return naive.ui.text(key)
    end,
  }
  return { kind = "window", key = key, resource = resource, min_height = 3, min_width = 8 }
end

t.it("propagates tab rows and orthogonal split minima without editing the tree", function()
  local tree = panes.new("layout", {
    kind = "split",
    direction = "down",
    children = {
      {
        kind = "tabs",
        children = {
          {
            kind = "split",
            direction = "down",
            children = {
              { kind = "tabs", children = { window("a"), window("b") } },
              { kind = "split", children = { window("c"), window("d") } },
            },
          },
          window("e"),
        },
      },
      window("f"),
    },
  })
  local before = tree:save()
  local function render(width, height)
    local ctx = { width = width, height = height, focused_group = "d" }
    return tree:render(ctx).render(width, height)
  end
  local full = render(17, 13)
  t.eq("split", full.kind)
  t.eq({ 9, 3 }, { rawget(full, "min_first"), rawget(full, "min_second") })
  local inner = full[1][2]
  t.eq({ 4, 3 }, { inner.min_first, inner.min_second })
  t.eq("column", render(17, 12).kind)
  t.eq("d", render(16, 1).key)
  t.eq(before, tree:save())
end)

t.it("renders singleton bars only on request and rejects duplicate hidden keys", function()
  local tree = panes.new("tools", { kind = "tabs", children = { window("tools") } })
  local ctx = { width = 80, height = 20 }
  t.eq("windows", tree:render(ctx).render(80, 20).kind)
  t.eq("column", tree:render(ctx, { show_single = true }).render(80, 20).kind)
  assert(not pcall(panes.new, "bad", { kind = "tabs", children = { window("x"), window("x") } }))
end)
