return function(app, native)
  local frame = app:inspect()
  local width, height = frame.size[1], frame.size[2]
  local out, text = {}, {}
  out[1] = string.format(
    '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="%d" height="%d" viewBox="0 0 %d %d" ' ..
    'shape-rendering="crispEdges" font-family="JetBrainsMono Nerd Font Mono,Menlo,DejaVu Sans Mono,monospace" font-size="15">',
    width * 9, height * 18, width * 9, height * 18)

  local start, background
  local function rect(y, stop)
    out[#out + 1] = string.format('<rect x="%d" y="%d" width="%d" height="18" fill="%s"/>',
      start * 9, y * 18, (stop - start) * 9, background or "black")
  end

  local cells, images
  if native then cells, images = app:native() else cells = app:cells() end
  for x, y, symbol, fg, bg, bold, italic, underline in cells do
    if x == 0 or bg ~= background then
      if x > 0 then rect(y, x) end
      start, background = x, bg
    end
    if x == width - 1 then rect(y, width) end
    if underline then
      text[#text + 1] = string.format('<rect x="%d" y="%d" width="9" height="1" fill="%s"/>', x * 9, y * 18 + 16, fg or "white")
    end
    if symbol ~= "" and symbol ~= " " then
      local label = symbol:gsub("&", "&amp;"):gsub("<", "&lt;"):gsub(">", "&gt;")
      text[#text + 1] = string.format(
        '<text x="%d" y="%d" fill="%s" font-weight="%s" font-style="%s">%s</text>',
        x * 9, y * 18 + 14, fg or "white", bold and "bold" or "normal", italic and "italic" or "normal", label)
    end
  end
  out[#out + 1] = table.concat(text)
  for _, layer in ipairs(images or {}) do
    local x, y, width, height = table.unpack(layer.destination)
    local sx, sy, sw, sh = table.unpack(layer.source)
    out[#out + 1] = string.format(
      '<svg x="%d" y="%d" width="%d" height="%d" viewBox="%d %d %d %d" preserveAspectRatio="none" overflow="hidden">' ..
      '<image width="%d" height="%d" xlink:href="data:image/png;base64,%s"/></svg>',
      x, y, width, height, sx, sy, sw, sh, layer.size[1], layer.size[2], layer.png)
  end
  if type(frame.cursor) == "table" then
    out[#out + 1] = string.format('<rect x="%d" y="%d" width="9" height="18" fill="white" opacity=".5"/>',
      frame.cursor[1] * 9, frame.cursor[2] * 18)
  end
  out[#out + 1] = "</svg>"
  return table.concat(out)
end
