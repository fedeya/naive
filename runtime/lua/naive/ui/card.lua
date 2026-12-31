local ui = naive.ui
local width, truncate = naive.str.width, naive.str.truncate

---@param hints Naive.CardHint[]
---@param cells integer
---@param compact? boolean Keep the last hint next to the others.
---@return Naive.Span[]
local function footer(hints, cells, compact)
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
  add(last, compact and (used == 0 and 0 or gap) or cells - used - size(last))
  return line
end

---@class Naive.CardBuilder
local M = { border = "none" }

---@param line Naive.Span[]
local function cells_of(line)
  local total = 0
  for _, span in ipairs(line) do
    total = total + width(span.text)
  end
  return total
end

---A row with one label at each end.
---@param left Naive.Span[]
---@param right Naive.Span[]
---@param room integer
---@return Naive.Node
local function ends(left, right, room)
  if cells_of(left) + cells_of(right) > room then
    right = {}
  end
  return ui.row { ui.text { left }, ui.text({ right }, { width = cells_of(right) }), height = 1 }
end

---@param spec Naive.Card
---@return Naive.FrameNode
local function card(spec)
  local margin, border = spec.margin or 2, spec.border
  if border == nil then
    border = M.border
  end
  local pad = spec.pad or 0
  if type(pad) == "number" then
    pad = { pad, pad }
  end
  local top, bottom = pad[1], pad[2]
  local cells = math.max(1, spec.width - 2 * margin)
  local side = ui.span((" "):rep(margin - 1))

  ---@param line? Naive.Line
  ---@param style? Naive.Style
  ---@param bold? boolean
  ---@return Naive.Span[]
  local function spans(line, style, bold)
    if type(line) == "table" then
      ---@cast line Naive.Span[]
      return line
    end
    ---@cast line string?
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
  local boxed = border ~= "none"
  local title = padded(spans(spec.title, "text", true), side, boxed and top == 0 and ui.span(" ") or nil)
  local status = padded(spans(spec.status, "muted"), ui.span(" "), side)
  local hints = spec.footer and spans(spec.footer)
    or padded(footer(spec.hints or {}, cells, boxed and bottom == 0), side, side)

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

  if boxed then
    local rows, room = {}, math.max(0, spec.width - 2)
    if top > 0 then
      rows = { ui.text("", { height = top - 1 }), ends(title, status, room) }
      title, status = {}, {}
    end
    rows[#rows + 1] = body
    if bottom > 0 then
      rows[#rows + 1] = ends({}, hints, room)
      rows[#rows + 1] = ui.text("", { height = bottom - 1 })
      hints = {}
    end
    return ui.frame {
      #rows > 1 and ui.column(rows) or body,
      title = title,
      status = status,
      footer = hints,
      border = border,
      style = "line",
      width = spec.width,
      height = spec.height,
    }
  end

  local frame = ui.frame { body, title = title, status = status, footer = hints, border = border }
  if top == 0 and bottom == 0 then
    frame.width, frame.height = spec.width, spec.height
    return frame
  end
  local column = ui.column {
    ui.text("", { height = top }),
    frame,
    ui.text("", { height = bottom }),
    width = spec.width,
    height = spec.height,
  }
  ---@cast column Naive.FrameNode
  return column
end

---@param ctx {width: integer, height: integer}
---@param spec Naive.CardFloat
---@return Naive.CardFloatView
function M.float(ctx, spec)
  local columns = math.max(3, math.min(ctx.width, ui.cells(spec.width, ctx.width)))
  local limit = math.max(3, math.min(ctx.height, ui.cells(spec.max_height or ctx.height, ctx.height)))
  local overflows = spec.rows + 2 > limit
  local space = (spec.rows + 6 <= limit or spec.scroll and overflows and limit >= 16) and 1 or 0
  local height = math.max(3, math.min(limit, spec.rows + 2 + 4 * space))
  return {
    x = spec.x,
    y = spec.y,
    anchor = spec.anchor,
    dim = spec.dim,
    background = spec.background,
    width = columns,
    height = height,
    rows = height - 2 - 4 * space,
    view = card {
      spec[1],
      width = columns,
      height = height,
      title = spec.title,
      status = spec.status,
      hints = spec.hints,
      footer = spec.footer,
      margin = spec.margin,
      inset = spec.inset,
      border = spec.border,
      pad = space,
      gap = space,
    },
  }
end

---@param move fun(step: integer)
---@param keys table<string, fun()>
---@param render function
---@return Naive.Float
function M.scrollable(move, keys, render)
  local function down() move(1) end
  local function up() move(-1) end
  local bindings = {
    q = ui.close, ["<Esc>"] = ui.close,
    j = down, k = up, ["<Down>"] = down, ["<Up>"] = up,
  }
  for key, action in pairs(keys) do bindings[key] = action end
  return { mode = "normal", keys = { n = bindings }, render = render }
end

return setmetatable(M, {
  __call = function(_, spec)
    return card(spec)
  end,
})
