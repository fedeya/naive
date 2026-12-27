local ui = naive.ui
local cells = naive.str.width

---A list of one-line rows in a document. Decorations stay out of searches and copies.
---@class Naive.RowsRow
---@field id string
---@field prefix? Naive.Span[] Before the text.
---@field text Naive.Span[] Cut to the narrowest reader of the buffer.
---@field trail? Naive.Span[] Right after the text.
---@field right? Naive.Span[] Against the right edge. A short row drops the last ones first.
---@field copy? string What a linewise copy takes. Rows without it are left out.
---@field background? Naive.Background
---@field on_activate? fun(ctx: table, view: Naive.RowsView) Enter or a click.

---@class Naive.RowsView
---@field buffer Naive.Document
---@field rows Naive.RowsRow[] Published in the last frame.
---@field by_id table<string, Naive.RowsRow>
local View = {}
View.__index = View

---@param spans Naive.Span[]
local function width(spans)
  local total = 0
  for _, span in ipairs(spans) do
    total = total + cells(span.text)
  end
  return total
end

---@param spans? Naive.Span[]
---@return Naive.Span[]
local function clean(spans)
  local result = {}
  for i, span in ipairs(spans or {}) do
    result[i] = { text = span.text:gsub("%c", " "), style = span.style, bold = span.bold, italic = span.italic }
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
    local size = cells(span.text)
    span.text = naive.str.truncate(span.text, room)
    result[#result + 1], room = span, room - size
  end
  return result
end

---@param row Naive.RowsRow
---@param columns integer
local function fit(row, columns)
  local prefix, trail, right = clean(row.prefix), clean(row.trail), clean(row.right)
  local room = columns - width(prefix) - width(trail) - 1
  local edge = width(right)
  while #right > 0 and room - edge - 1 < 8 do
    edge = edge - cells(table.remove(right).text)
  end
  if #right > 0 then
    room = room - edge - 1
  end
  local text = clip(clean(row.text), math.max(1, room))
  local used = width(prefix) + width(text) + width(trail) + edge
  return prefix, text, { trail = trail, right = right, used = used, background = row.background }
end

---@param out string[]
---@param spans Naive.Span[]
local function describe(out, spans)
  for _, span in ipairs(spans) do
    out[#out + 1] = ("%s\1%s\1%s\1%s"):format(span.text, span.style or "", span.bold == true, span.italic == true)
  end
  out[#out + 1] = "\2"
end

---@param widths integer[]
function View:publish(widths)
  if not self.mapped then
    self:map()
  end
  local columns, rows = math.min(table.unpack(widths)), self.latest
  if rows == self.rows and columns == self.columns then
    return
  end
  local items, by_id, looks, seen = {}, {}, {}, {}
  for i, row in ipairs(rows) do
    local prefix, text, look = fit(row, columns)
    items[i] = {
      id = row.id,
      lines = { { id = "row", spans = text, prefix = #prefix > 0 and prefix or nil, version = row.copy } },
    }
    by_id[row.id], looks[row.id] = row, look
    seen[#seen + 1] = row.id .. "\1" .. (row.copy or "\2")
    describe(seen, prefix)
    describe(seen, text)
  end
  local content = table.concat(seen, "\3")
  if content ~= self.content then
    self.buffer:replace(items)
  end
  self.rows, self.by_id, self.looks = rows, by_id, looks
  self.columns, self.content = columns, content
end

function View:map()
  self.mapped = true
  naive.keymap.set("n", "i", "<Cmd>prompt.insert<CR>", { buffer = self.buffer, desc = "Write a prompt" })
  for keys, run in pairs(self.keys) do
    naive.keymap.set("n", keys, function(ctx)
      run(self.by_id[ctx.target.item], ctx, self)
      ui.redraw()
      return ctx:handled()
    end, { buffer = self.buffer, target = "item", desc = self.descriptions[keys] })
  end
end

---Drop the rows, for example when no reader shows them any more.
function View:clear()
  self.rows, self.by_id, self.looks, self.latest, self.jumps = {}, {}, {}, {}, {}
  self.columns, self.content = nil, nil
  self.buffer:replace {}
end

---Put the cursor on a row that the next frame shows.
---@param ctx table Of the reader that ran the action.
---@param id string
function View:jump(ctx, id)
  self.jumps[ctx.key] = { item = id }
end

---@param rows Naive.RowsRow[]
---@param opts table Options of `ui.document`. `reader` is the qualified key in a window.
---@return Naive.Node
function View:document(rows, opts)
  local reader = opts.reader or opts.key
  opts.reader, self.latest = nil, rows
  opts.buffer, opts.prepare, opts.decorate = self.buffer, self.prepare, self.decorate
  opts.export_lines, opts.navigate = self.export, self.jumps[reader]
  opts.activate_on_click, opts.focus_on_click = true, false
  opts.on_present = function()
    self.jumps[reader] = nil
  end
  return ui.document(opts)
end

local M = {}
local views = setmetatable({}, { __mode = "k" })

---The rows of a resource under a key. Its mappings are installed before the first frame.
---@param resource Naive.WindowResource
---@param key string
---@param keys? table<string, {[1]: fun(row: Naive.RowsRow?, ctx: table, view: Naive.RowsView), desc?: string}> More mappings for the row under the cursor.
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
