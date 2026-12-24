-- Draw contiguous runs of background color behind the glyphs.
return function(app)
  local frame = app:inspect()
  local width, height = frame.size[1], frame.size[2]
  local out, text = {}, {}
  out[1] = string.format(
    '<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="%d" viewBox="0 0 %d %d" ' ..
    'shape-rendering="crispEdges" font-family="JetBrainsMono Nerd Font Mono,Menlo,DejaVu Sans Mono,monospace" font-size="15">',
    width * 9, height * 18, width * 9, height * 18)

  local start, background
  local function rect(y, stop)
    out[#out + 1] = string.format('<rect x="%d" y="%d" width="%d" height="18" fill="%s"/>',
      start * 9, y * 18, (stop - start) * 9, background or "black")
  end

  for x, y, symbol, fg, bg, bold, italic in app:cells() do
    if x == 0 or bg ~= background then
      if x > 0 then rect(y, x) end
      start, background = x, bg
    end
    if x == width - 1 then rect(y, width) end
    if symbol ~= "" and symbol ~= " " then
      local label = symbol:gsub("&", "&amp;"):gsub("<", "&lt;"):gsub(">", "&gt;")
      text[#text + 1] = string.format(
        '<text x="%d" y="%d" fill="%s" font-weight="%s" font-style="%s">%s</text>',
        x * 9, y * 18 + 14, fg or "white", bold and "bold" or "normal", italic and "italic" or "normal", label)
    end
  end
  out[#out + 1] = table.concat(text)
  if type(frame.cursor) == "table" then
    out[#out + 1] = string.format('<rect x="%d" y="%d" width="9" height="18" fill="white" opacity=".5"/>',
      frame.cursor[1] * 9, frame.cursor[2] * 18)
  end
  out[#out + 1] = "</svg>"
  return table.concat(out)
end
