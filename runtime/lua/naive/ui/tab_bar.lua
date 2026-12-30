local ui = require("naive.ui")

return function(key, items, active, label, select_item)
  return ui.text(function(width)
    local count = math.min(#items, math.max(1, width // 8))
    local first = math.max(1, math.min(active - count // 2, #items - count + 1))
    local size = math.min(26, width // count)
    local spans = { background = "panel" }
    for i = first, first + count - 1 do
      local item = items[i]
      local name = label(item, i):gsub("%c", " ")
      local padding = naive.str.width(name) + 4 <= size and "  " or size >= 4 and " " or ""
      local text = padding .. naive.str.truncate(name, size - 2 * #padding) .. padding
      local span = ui.span(text, i == active and "tabs.active" or "tabs.inactive")
      span.on_click = function()
        select_item(item)
      end
      spans[#spans + 1] = span
    end
    return { spans }
  end, { key = key, height = 1 })
end
