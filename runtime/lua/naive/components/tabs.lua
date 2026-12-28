local tab_bar = require("naive.ui.tab_bar")
local root = { scope = "root" }

local function title(ctx, item)
  if item.name ~= "" then return item.name end
  if not item.key then return ctx.active and "Agent" or "Home" end
  local leaf = naive.tabs.tree():get(item.key)
  local resource = ctx.windows[item.key] or (leaf and leaf.resource)
  if resource and resource.kind == "conversation" then
    for _, session in ipairs(ctx.sessions) do
      if session.conversation == resource then return require("naive.conversation").title(session) end
    end
  end
  local name = resource and naive.resources.title(resource) or ""
  return name ~= "" and name or "shell"
end

---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  if ctx.height < 8 or not naive.tabs.visible(root) then return end
  return tab_bar("tabs", naive.tabs.list(root), naive.tabs.current(root), function(item, i)
    return ("%d: %s"):format(i, title(ctx, item))
  end, function(item)
    for index, live in ipairs(naive.tabs.list(root)) do
      if live.key == item.key then return naive.tabs.select(index, root) end
    end
  end)
end
