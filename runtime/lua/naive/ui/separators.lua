local ui = naive.ui

-- A child divider ends one cell before the divider it meets. Two ends
-- pointing at the same cell make a four-way intersection. The cells that
-- touch the focused window, corners included, use the active highlight.
return function(rects, focused)
  local joins = {}
  local function join(x, y, glyph)
    local row = joins[y] or {}
    row[x] = row[x] and "┼" or glyph
    joins[y] = row
  end
  for _, r in ipairs(rects) do
    if r.width == 1 then
      join(r.x, r.y - 1, "┬")
      join(r.x, r.y + r.height, "┴")
    else
      join(r.x - 1, r.y, "├")
      join(r.x + r.width, r.y, "┤")
    end
  end
  local function highlight(x, y)
    local f = focused
    local active = f and x >= f.x - 1 and x <= f.x + f.width
      and y >= f.y - 1 and y <= f.y + f.height
    -- A shared edge alone cannot tell two windows apart. Give the left
    -- window the top half, or the upper window the left half.
    if active and #rects == 1 then
      local r = rects[1]
      if r.width == 1 then
        active = (f.x < r.x) == (y - r.y < (r.height + 1) // 2)
      else
        active = (f.y < r.y) == (x - r.x < (r.width + 1) // 2)
      end
    end
    return active and "window.separator.active" or "window.separator"
  end

  local result = {}
  for i, r in ipairs(rects) do
    local lines = {}
    for y = r.y, r.y + r.height - 1 do
      local row, spans, chars, current = joins[y] or {}, {}, {}, nil
      for x = r.x, r.x + r.width - 1 do
        local group = highlight(x, y)
        if current and group ~= current then
          spans[#spans + 1] = ui.span(table.concat(chars), current)
          chars = {}
        end
        current = group
        chars[#chars + 1] = row[x] or (r.width == 1 and "│" or "─")
      end
      spans[#spans + 1] = ui.span(table.concat(chars), current)
      lines[#lines + 1] = spans
    end
    result[i] = lines
  end
  return result
end
