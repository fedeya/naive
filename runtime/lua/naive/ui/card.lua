local ui = naive.ui
local width, truncate = naive.str.width, naive.str.truncate

---@param hints Naive.CardHint[]
---@param cells integer
---@return Naive.Span[]
local function footer(hints, cells)
  local gap = cells >= 60 and 4 or 2
  local keys, total = {}, 0
  for i, hint in ipairs(hints) do
    keys[i] = hint[1]
    total = total + width(hint[1]) + 1 + width(hint[2]) + (i > 1 and gap or 0)
  end
  if total > cells then
    for i, key in ipairs(keys) do
      keys[i] = key:gsub("^Ctrl%-", "^")
    end
  end
  local function size(i)
    return width(keys[i]) + 1 + width(hints[i][2])
  end

  local line, used = {}, 0
  local function add(i, space)
    line[#line + 1] = ui.span((" "):rep(space) .. keys[i], "accent", true)
    line[#line + 1] = ui.span(" " .. hints[i][2], "muted")
    used = used + space + size(i)
  end
  local last = #hints
  if last == 0 or size(last) > cells then
    return line
  end
  for i = 1, last - 1 do
    local space = used == 0 and 0 or gap
    if used + space + size(i) + gap + size(last) > cells then
      break
    end
    add(i, space)
  end
  add(last, cells - used - size(last))
  return line
end

---@param spec Naive.Card
---@return Naive.Node
return function(spec)
  local margin, pad = spec.margin or 2, spec.pad or 0
  local cells = math.max(1, spec.width - 2 * margin)
  local side = ui.span((" "):rep(margin - 1))

  ---@param line? Naive.Line
  ---@param style? Naive.Style
  ---@param bold? boolean
  ---@return Naive.Span[]
  local function spans(line, style, bold)
    if type(line) == "table" then
      return line
    end
    return line and line ~= "" and { ui.span(truncate(line, cells), style, bold) } or {}
  end
  local function padded(line, before, after)
    if #line == 0 then
      return line
    end
    line = { before, table.unpack(line) }
    line[#line + 1] = after
    return line
  end
  local title = padded(spans(spec.title, "text", true), side)
  local status = padded(spans(spec.status, "muted"), ui.span(" "), side)

  local body = spec[1]
  if spec.inset and margin > 1 then
    body = ui.row {
      ui.text("", { width = margin - 1 }),
      body,
      ui.text("", { width = margin - 1 }),
    }
  end
  local gap = spec.gap or 0
  if gap > 0 then
    body = ui.column { ui.text("", { height = gap }), body, ui.text("", { height = gap }) }
  end
  local hints = spec.footer or padded(footer(spec.hints or {}, cells), side, side)
  local frame = ui.frame { body, title = title, status = status, footer = hints, border = false }
  if pad == 0 then
    frame.width, frame.height = spec.width, spec.height
    return frame
  end
  return ui.column {
    ui.text("", { height = pad }),
    frame,
    ui.text("", { height = pad }),
    width = spec.width,
    height = spec.height,
  }
end
