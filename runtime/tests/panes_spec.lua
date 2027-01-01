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

t.it("opens background panes without stealing focus, root tabs or zoom, and lets rules cancel", function()
  local focused = {}
  local original_focus = naive.windows.focus_group
  local original_current = naive.windows.current
  naive.windows.focus_group = function(key)
    focused[#focused + 1] = key
  end
  naive.windows.current = function()
    return nil
  end
  local cleanup <close> = setmetatable({}, {
    __close = function()
      naive.windows.focus_group = original_focus
      naive.windows.current = original_current
    end,
  })

  local function res(label)
    return naive.resources.create {
      render = function()
        return naive.ui.text(label)
      end,
    }
  end

  local chat, shell, epic, diff = res("chat"), res("shell"), res("epic"), res("diff")
  local tree = panes.new("s", {
    kind = "tabs",
    name = "session",
    active = 1,
    children = {
      { kind = "window", key = "chat", resource = chat },
      { kind = "window", key = "shell", resource = shell },
    },
  })
  tree:register(function(req)
    if req.origin == "blocked" then
      return false
    end
    if req.origin == "agent" then
      return { group = "context", direction = "right" }
    end
  end)

  t.eq(nil, tree:open(epic, { origin = "blocked", focus = false, session = 1 }))
  t.eq(nil, tree:group("context"))
  t.eq(0, #focused)

  tree.zoomed = "chat"
  local epic_leaf = assert(tree:open(epic, { origin = "agent", focus = false, fallback = "chat", session = 1 }))
  t.eq(0, #focused)
  t.eq("chat", tree.zoomed)
  local split = tree:parent(epic_leaf.key, "split")
  t.eq(1, split.active)
  local ctx_group = assert(tree:group("context"))
  t.eq(1, ctx_group.active)

  tree.root.active = 2
  local diff_leaf = assert(tree:open(diff, { origin = "agent", focus = false, fallback = "chat", session = 1 }))
  t.eq(0, #focused)
  t.eq(2, tree.root.active)
  t.eq(2, ctx_group.active)
  t.eq(diff_leaf.key, ctx_group.children[ctx_group.active].key)

  naive.windows.current = function()
    return { group = diff_leaf.key }
  end
  local reused_while_focused = assert(tree:open(epic, { origin = "agent", focus = false, reuse = true, session = 1 }))
  t.eq(epic_leaf.key, reused_while_focused.key)
  t.eq(2, ctx_group.active)
  naive.windows.current = function()
    return nil
  end

  local reused = assert(tree:open(epic, { origin = "agent", focus = false, reuse = true, session = 1 }))
  t.eq(epic_leaf.key, reused.key)
  t.eq(1, ctx_group.active)
  t.eq(2, tree.root.active)
  t.eq(0, #focused)

  local bg_tab = assert(tree:open(res("bg"), { group = "session", focus = false, session = 1 }))
  t.eq(3, #tree.root.children)
  t.eq(2, tree.root.active)
  t.eq(bg_tab.key, tree.root.children[3].key)
  t.eq(0, #focused)
end)
