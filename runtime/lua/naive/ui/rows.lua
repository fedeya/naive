local ui = naive.ui
local cells = naive.str.width

---A list of rows in a document. Decorations stay out of searches and copies.
---@class Naive.RowsRow
---@field id string
---@field prefix? Naive.Span[] Before the text.
---@field text Naive.Span[] Cut to the narrowest reader of the buffer.
---@field subtitle? Naive.Span[] Decorative second line aligned with the text. Moves trail and right to that line.
---@field subtitle_indent? integer Leading cells on the second line. Defaults to the width of the prefix.
---@field trail? Naive.Span[] Right after the text.
---@field right? Naive.Span[] Against the right edge. A short row drops the last ones first.
---@field min_text? integer Minimum text or subtitle width before dropping right-hand details. Defaults to eight cells.
---@field copy? string What a linewise copy takes. Rows without it are left out.
---@field background? Naive.Background
---@field on_activate? fun(ctx: table, view: Naive.RowsView) Enter or a click.

---@class Naive.RowsView
---@field buffer Naive.Document
---@field rows Naive.RowsRow[] Copy of the list as last published.
---@field by_id table<string, Naive.RowsRow> The same copies by ID.
local View = {}
View.__index = View

---@param spans Naive.Span[]
local function width(spans)
  local total = 0
  for _, span in ipairs(spans) do
    total = total + cells(span.display or span.text)
  end
  return total
end

---@param spans? Naive.Span[]
---@return Naive.Span[]
local function clean(spans)
  local result = {}
  for i, span in ipairs(spans or {}) do
    result[i] = {
      text = span.text:gsub("%c", " "),
      display = span.display and span.display:gsub("%c", " "),
      style = span.style,
      bold = span.bold,
      italic = span.italic,
      priority = span.priority,
    }
  end
  return result
end

---@param spans Naive.Span[]
---@param room integer
---@return Naive.Span[]
local function clip(spans, room)
  if width(spans) <= room then
    return spans
  end
  local result = {}
  for _, span in ipairs(spans) do
    if room <= 0 then
      break
    end
    local field = span.display and "display" or "text"
    local size = cells(span[field])
    if size > room then
      span[field] = naive.str.truncate(span[field], room)
      if span.display and cells(span.display) == 0 then
        break
      end
    end
    result[#result + 1], room = span, room - size
  end
  return result
end

---@generic T: table
---@param source T
---@return T
local function copy(source)
  local result = {}
  for key, value in pairs(source) do
    result[key] = value
  end
  return result
end

---Later changes to the caller's rows cannot reach the ones on screen.
---@param rows Naive.RowsRow[]
---@return Naive.RowsRow[]
local function snapshot(rows)
  local result = copy(rows)
  for i, row in ipairs(rows) do
    row = copy(row)
    for _, part in ipairs { "prefix", "text", "subtitle", "trail", "right" } do
      local spans = row[part] and copy(row[part])
      for n, span in ipairs(spans or {}) do
        spans[n] = copy(span)
      end
      row[part] = spans
    end
    result[i] = row
  end
  return result
end

---Give up indentation before marks. The last span separates them from the text.
---@param spans Naive.Span[]
---@param room integer
---@return Naive.Span[]
local function squeeze(spans, room)
  for i = #spans - 1, 1, -1 do
    local excess = width(spans) - room
    if excess <= 0 then
      break
    end
    local span = spans[i]
    local field = span.display and "display" or "text"
    local blanks = #span[field]:match("^ *")
    span[field] = span[field]:sub(math.min(blanks, excess) + 1)
    if span.display == "" then
      table.remove(spans, i)
    end
  end
  return spans
end

---@param row Naive.RowsRow
---@param columns integer
local function fit(row, columns)
  local title = clean(row.text)
  local content = row.subtitle and clean(row.subtitle) or title
  local trail, right = clean(row.trail), clean(row.right)
  local least = math.min(width(content), 4)
  local prefix_room = math.max(0, columns - math.max(1, least) - 1)
  local prefix = clip(squeeze(clean(row.prefix), prefix_room), prefix_room)
  local fixed = row.subtitle and row.subtitle_indent
  local indent = fixed and math.max(0, math.min(fixed, prefix_room)) or width(prefix)
  local room = columns - indent - width(trail) - 1
  if room < least then
    room, trail = room + width(trail), {}
  end
  local edge = width(right)
  local minimum = row.min_text or 8
  if not fixed and row.min_text and edge > 0 and room < minimum + edge + 1 then
    prefix = squeeze(prefix, math.max(0, columns - width(trail) - minimum - edge - 2))
    indent = width(prefix)
    room = columns - indent - width(trail) - 1
  end
  while #right > 0 and room - edge - 1 < minimum do
    local drop, lowest = #right, right[#right].priority or 0
    for i = #right - 1, 1, -1 do
      local priority = right[i].priority or 0
      if priority < lowest then
        drop, lowest = i, priority
      end
    end
    local removed = table.remove(right, drop)
    edge = edge - cells(removed.display or removed.text)
    if drop == 1 and right[1] then
      local first = right[1]
      local field = first.display and "display" or "text"
      local trimmed = first[field]:gsub("^ +", "")
      if trimmed ~= first[field] then
        edge = edge - (cells(first[field]) - cells(trimmed))
        first[field] = trimmed
      end
    end
  end
  if #right > 0 then
    room = room - edge - 1
  end
  local text = clip(content, math.max(1, room))
  local used = indent + width(text) + width(trail) + edge
  local subtitle
  if row.subtitle then
    subtitle = { ui.span((" "):rep(indent)) }
    table.move(text, 1, #text, 2, subtitle)
    text = clip(title, math.max(1, columns - width(prefix) - 1))
  end
  return prefix, text, { subtitle = subtitle, trail = trail, right = right, used = used, background = row.background }
end

---@param out string[]
---@param spans Naive.Span[]
local function describe(out, spans)
  for _, span in ipairs(spans) do
    out[#out + 1] = ("%s\1%s\1%s\1%s\1%s"):format(
      span.text,
      span.display or "",
      span.style or "",
      span.bold == true,
      span.italic == true
    )
  end
  out[#out + 1] = "\2"
end

---@param widths integer[]
function View:publish(widths)
  if not self.mapped then
    self:map()
  end
  local columns = math.min(table.unpack(widths))
  if not self.stale and columns == self.columns then
    return
  end
  local rows = self.stale and snapshot(self.latest) or self.rows
  local items, by_id, looks, seen = {}, {}, {}, {}
  for i, row in ipairs(rows) do
    local prefix, text, look = fit(row, columns)
    items[i] = {
      id = row.id, virt_lines = look.subtitle and { look.subtitle },
      lines = { { id = "row", spans = text, prefix = #prefix > 0 and prefix or nil, version = row.copy } },
    }
    by_id[row.id], looks[row.id] = row, look
    seen[#seen + 1] = (row.subtitle and "2" or "1") .. row.id .. "\1" .. (row.copy or "\2")
    describe(seen, prefix)
    describe(seen, text)
    if look.subtitle then describe(seen, look.subtitle) end
  end
  local content = table.concat(seen, "\3")
  if content ~= self.content then
    self.buffer:replace(items)
  end
  self.rows, self.by_id, self.looks = rows, by_id, looks
  self.columns, self.content, self.stale = columns, content, false
end

function View:map()
  self.mapped = true
  for keys, run in pairs(self.keys) do
    local desc = self.descriptions[keys]
    if type(run) == "string" then
      naive.keymap.set("n", keys, run, { buffer = self.buffer, desc = desc })
    else
      naive.keymap.set("n", keys, function(ctx)
        run(self.by_id[ctx.target.item], ctx, self)
        ui.redraw()
        return ctx:handled()
      end, { buffer = self.buffer, target = "item", desc = desc })
    end
  end
end

---Drop the rows, for example when no reader shows them any more.
function View:clear()
  self.rows, self.by_id, self.looks, self.latest, self.jumps = {}, {}, {}, {}, {}
  self.columns, self.content, self.stale = nil, nil, true
  self.buffer:replace {}
end

---Put the cursor on a row that the next frame shows.
---@param ctx table Of the reader that ran the action.
---@param id string
function View:jump(ctx, id)
  self.jumps[ctx.key] = { request = { item = id } }
end

---Mount the rows. The view supplies the buffer, `prepare`, `decorate` and
---`export_lines`. A click runs a row without taking the focus by default.
---@param rows Naive.RowsRow[]
---@param opts table Options of `ui.document`. `reader` is the qualified key in a window.
---@return Naive.Node
function View:document(rows, opts)
  opts = copy(opts)
  local reader, navigate, on_present = opts.reader or opts.key, opts.navigate, opts.on_present
  opts.reader, self.latest, self.stale = nil, rows, true
  opts.buffer, opts.prepare, opts.decorate, opts.export_lines = self.buffer, self.prepare, self.decorate, self.export
  if opts.activate_on_click == nil then
    opts.activate_on_click = true
  end
  if opts.focus_on_click == nil then
    opts.focus_on_click = false
  end
  local jump = self.jumps[reader]
  if jump and not jump.shown then
    jump.over = navigate
  elseif jump and (not navigate or navigate ~= jump.over) then
    self.jumps[reader], jump = nil, nil
  end
  opts.navigate = jump and jump.request or navigate
  opts.on_present = function()
    if jump then
      jump.shown = true
    end
    if on_present then
      on_present()
    end
  end
  return ui.document(opts)
end

local M = {}
local views = setmetatable({}, { __mode = "k" })

---The rows of a resource under a key. Its mappings are installed before the first frame.
---@param resource Naive.WindowResource
---@param key string
---@param keys? table<string, {[1]: string|fun(row: Naive.RowsRow?, ctx: table, view: Naive.RowsView), desc?: string}> More mappings. A function gets the row under the cursor and a string is any right-hand side.
---@return Naive.RowsView
function M.view(resource, key, keys)
  local buffer = naive.buffers.get_or_create(resource, key)
  if views[buffer] then
    return views[buffer]
  end
  local view = setmetatable({
    buffer = buffer,
    rows = {},
    by_id = {},
    looks = {},
    jumps = {},
    latest = {},
    stale = true,
    keys = {
      ["<CR>"] = function(row, ctx, self)
        if row and row.on_activate then
          row.on_activate(ctx, self)
        end
      end,
    },
    descriptions = { ["<CR>"] = "Open or fold" },
  }, View)
  for lhs, map in pairs(keys or {}) do
    view.keys[lhs], view.descriptions[lhs] = map[1], map.desc
  end
  view.prepare = function(widths)
    view:publish(widths)
  end
  view.decorate = function(position, columns)
    local look = view.looks[position.item]
    if not look then
      return
    end
    local suffix = table.move(look.trail, 1, #look.trail, 1, {})
    if #look.right > 0 then
      suffix[#suffix + 1] = ui.span((" "):rep(columns - look.used - 1))
      table.move(look.right, 1, #look.right, #suffix + 1, suffix)
    end
    return { background = look.background, suffix = suffix }
  end
  view.export = function(lines)
    local copied = {}
    for _, line in ipairs(lines) do
      local row = view.by_id[line.item]
      if row and row.copy then
        copied[#copied + 1] = row.copy
      end
    end
    if #copied > 0 then
      return table.concat(copied, "\n")
    end
    naive.notify("Nothing to copy")
  end
  views[buffer] = view
  return view
end

return M
