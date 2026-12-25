local ui = naive.ui

-- A child divider ends one cell before the divider it meets. Two ends
-- pointing at the same cell make a four-way intersection.
return function(rects)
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

  local result = {}
  for i, r in ipairs(rects) do
    local lines = {}
    for y = r.y, r.y + r.height - 1 do
      local row, chars = joins[y] or {}, {}
      for x = r.x, r.x + r.width - 1 do
        chars[#chars + 1] = row[x] or (r.width == 1 and "│" or "─")
      end
      lines[#lines + 1] = { ui.span(table.concat(chars), "window.separator") }
    end
    result[i] = lines
  end
  return result
end
