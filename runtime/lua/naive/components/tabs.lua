local ui = require("naive.ui")

---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  if ctx.height < 8 or not naive.tabs.visible(nil, true) then return end
  local items = naive.tabs.list(nil, true)
  local active = 1
  for i, item in ipairs(items) do
    if item.active then active = i end
  end
  return ui.text(function(width)
    local count = math.max(1, math.min(#items, width // 10))
    local size = math.min(24, width // count)
    local first = math.max(1, math.min(active - count // 2, #items - count + 1))
    local spans = { background = "panel" }
    for i = first, first + count - 1 do
      local item = items[i]
      local name = item.name
      if name == "" then
        if item.key then
          local leaf = naive.tabs.tree():get(item.key)
          local resource = ctx.windows[item.key] or (leaf and leaf.resource)
          name = resource and naive.resources.title(resource) or ""
          if resource and resource.kind == "conversation" then
            for _, session in ipairs(ctx.sessions) do
              if session.conversation == resource then
                name = require("naive.conversation").title(session)
                break
              end
            end
          end
          if name == "" then name = "shell" end
        else
          name = ctx.active and "Agent" or "Home"
        end
      end
      local prefix = ("  %d: "):format(i)
      local label = prefix .. naive.str.truncate(name:gsub("%c", " "), math.max(0, size - #prefix - 1)) .. " "
      local span = ui.span(label, item.active and "tabs.active" or "tabs.inactive")
      span.on_click = function()
        for index, live in ipairs(naive.tabs.list(nil, true)) do
          if live.key == item.key then return naive.tabs.select(index, true) end
        end
      end
      spans[#spans + 1] = span
    end
    return { spans }
  end, { key = "tabs", height = 1 })
end
