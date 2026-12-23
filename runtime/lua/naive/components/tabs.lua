local ui = require("naive.ui")

---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  local id = ctx.active or 0
  if ctx.height < 8 or not naive.tabs.visible(id) then return end
  local items = naive.tabs.list(id)
  local active = 1
  for i, item in ipairs(items) do
    if item.active then active = i end
  end
  return ui.bar {
    key = "tabs",
    background = "panel",
    render = function(width, title)
      local count = math.max(1, math.min(#items, width // 10))
      local size = math.min(24, width // count)
      local first = math.max(1, math.min(active - count // 2, #items - count + 1))
      local spans = {}
      for i = first, first + count - 1 do
        local item = items[i]
        local name = item.name
        if name == "" then
          if item.group then
            local resource = ctx.groups[item.group]
            name = resource and title(resource) or ""
            if name == "" then name = "shell" end
          else
            name = ctx.active and "Agent" or "Home"
          end
        end
        local prefix = ("  %d: "):format(i)
        local label = prefix .. naive.str.truncate(name:gsub("%c", " "), math.max(0, size - #prefix - 1)) .. " "
        local span = ui.span(label, item.active and "accent" or "muted")
        span.on_click = function()
          if naive.windows.session() ~= id then return end
          -- A background shell can exit between display and click.
          for index, live in ipairs(naive.tabs.list(id)) do
            if live.group == item.group then return naive.tabs.select(index) end
          end
        end
        spans[#spans + 1] = span
      end
      return spans
    end,
  }
end
