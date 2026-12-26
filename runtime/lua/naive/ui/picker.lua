-- The bundled picker. The host only supplies the float, its text field and keys.
local ui = require("naive.ui")
local fuzzy = require("naive.ui.fuzzy")
local width = naive.str.width

local M = {}

---@class Naive.PickerEntry
---@field item any
---@field label string
---@field label_len integer
---@field detail string
---@field marked boolean
---@field icon Naive.Span
---@field text Naive.FuzzyText
---@field positions table<integer, true>

---@alias Naive.PickerBinding string|Naive.PickerAction|Naive.SelectAction<any>|false

---@class Naive.Picker
---@field opts Naive.SelectOptions<any>
---@field on_choice fun(item: any, action?: Naive.SelectAction<any>)
---@field bindings table<string, table<string, Naive.PickerBinding>>
---@field items any[]
---@field entries table<any, Naive.PickerEntry>
---@field matches Naive.PickerEntry[]
---@field query string
---@field selected integer
---@field top integer First visible row.
---@field page integer Visible rows.
---@field float Naive.Float
---@field loading boolean
---@field confirm_on_load? fun()
---@field label_width integer
---@field detail_width integer
---@field moved_to any Last item reported to on_move.
---@field preview_top integer Rows scrolled from the edge that shows first.
---@field preview_page integer
local Picker = {}
Picker.__index = Picker

---@type table<string, Naive.PickerAction>
M.actions = {
  next = function(picker) picker:move(1) end,
  previous = function(picker) picker:move(-1) end,
  half_page_down = function(picker) picker:move(math.max(1, picker.page // 2)) end,
  half_page_up = function(picker) picker:move(-math.max(1, picker.page // 2)) end,
  first = function(picker) picker:select(1) end,
  last = function(picker) picker:select(#picker.matches) end,
  confirm = function(picker) picker:confirm() end,
  close = function(picker) picker:close() end,
  preview_down = function(picker) picker:scroll_preview(math.max(1, picker.preview_page // 2)) end,
  preview_up = function(picker) picker:scroll_preview(-math.max(1, picker.preview_page // 2)) end,
}

-- Vim edits the filter with every key that is not listed here.
---@type {n: Naive.PickerKeyMap, i: Naive.PickerKeyMap}
M.keys = {
  i = {
    ["<C-n>"] = "next", ["<C-p>"] = "previous",
    ["<C-j>"] = "next", ["<C-k>"] = "previous",
    ["<Down>"] = "next", ["<Up>"] = "previous",
    ["<Tab>"] = "next", ["<S-Tab>"] = "previous",
    ["<PageDown>"] = "half_page_down", ["<PageUp>"] = "half_page_up",
    ["<C-f>"] = "preview_down", ["<C-b>"] = "preview_up",
    ["<CR>"] = "confirm", ["<C-c>"] = "close",
  },
  n = {
    j = "next", k = "previous",
    ["<C-n>"] = "next", ["<C-p>"] = "previous",
    ["<C-j>"] = "next", ["<C-k>"] = "previous",
    ["<Down>"] = "next", ["<Up>"] = "previous",
    ["<Tab>"] = "next", ["<S-Tab>"] = "previous",
    gg = "first", G = "last",
    ["<C-d>"] = "half_page_down", ["<C-u>"] = "half_page_up",
    ["<PageDown>"] = "half_page_down", ["<PageUp>"] = "half_page_up",
    ["<C-f>"] = "preview_down", ["<C-b>"] = "preview_up",
    ["<CR>"] = "confirm", q = "close", ["<Esc>"] = "close", ["<C-c>"] = "close",
  },
}

local function preview_width(columns)
  return math.min(112, ui.cells(0.92, columns))
end

-- Keep room for the conversation even when there are only a few results.
---@param ctx Naive.PickerContext
---@return Naive.PickerLayout
local function expanded_layout(ctx)
  local columns = preview_width(ctx.width)
  local height = math.min(24, ui.cells(0.85, ctx.height))
  local placement, size
  if ctx.preview and columns >= 88 then
    placement, size = "right", 0.55
  elseif ctx.preview and height >= 18 then
    -- Leave whole pairs of lines for the list above the preview.
    local items = math.min(math.max(1, ctx.total), (height - 4) // 4)
    placement, size = "below", height - 4 - items * 2
  end
  return {
    width = columns, height = height,
    preview = placement, preview_size = size,
  }
end

-- Size the dialog for every row, so it holds still while the filter narrows them.
---@param ctx Naive.PickerContext
---@return Naive.PickerLayout
function M.layout(ctx)
  if ctx.expanded then return expanded_layout(ctx) end
  local rows = ctx.loading and ctx.height or math.max(1, ctx.total)
  local side = ctx.preview and ctx.width >= 100 and (not ctx.max_width or ctx.max_width >= 92)
  local below = ctx.preview and not side and ctx.height >= 26 and (not ctx.max_height or ctx.max_height >= 15)
  local cap = (side or below) and 20 or 16
  local limit = math.max(5, math.min(ctx.max_height or cap, cap, ctx.height - 2, math.max(12, ui.cells(0.6, ctx.height))))
  local columns = side and preview_width(ctx.width) or math.min(64, ui.cells(0.84, ctx.width))
  if ctx.max_width then columns = math.min(ctx.max_width, columns) end
  local height = math.min(limit, rows + 4)
  if side then height = math.max(height, ui.cells(0.75, limit)) end
  local extra = 0
  if below then
    height = math.min(height, ui.cells(0.55, limit))
    extra = math.min(limit - height, ui.cells(0.55, limit))
  end
  return {
    width = columns,
    height = height + extra,
    y = math.max(0, (ctx.height - limit) // 2),
    preview = side and "right" or below and "below" or nil,
    preview_size = side and 0.5 or extra,
  }
end

---@param item any
---@return Naive.PickerEntry
function Picker:entry(item)
  local entry = self.entries[item]
  if not entry then
    local label, detail, marked = (self.opts.format_item or tostring)(item)
    entry = {
      item = item, label = label, label_len = utf8.len(label) or #label, detail = detail or "", marked = marked == true,
      icon = type(marked) == "table" and marked or ui.span(marked and "●" or " ", "info"),
      text = fuzzy.prepare(self.opts.search_detail and detail and label .. " " .. detail or label),
      positions = {},
    }
    self.entries[item] = entry
  end
  return entry
end

function Picker:filter()
  local opts, query = self.opts, self.query
  local custom = opts.filter and opts.filter(self.items, query)
  local compiled = fuzzy.compile(query)
  ---@type Naive.PickerEntry[], table<Naive.PickerEntry, {score: number, index: integer}>
  local matches, ranks = {}, {}
  for index, item in ipairs(custom or self.items) do
    local entry = self:entry(item)
    local score, positions = fuzzy.match(entry.text, compiled)
    if score or custom then
      entry.positions = positions
      matches[#matches + 1] = entry
      ranks[entry] = { score = score or 0, index = index }
    end
  end
  if not custom and #compiled > 0 then
    table.sort(matches, function(a, b)
      local left, right = ranks[a], ranks[b]
      if left.score ~= right.score then return left.score > right.score end
      return left.index < right.index
    end)
  end
  self.matches = matches
  local selected = 1
  if opts.start_on_marked and query == "" then
    for i, entry in ipairs(matches) do
      if entry.marked then
        selected = i
        break
      end
    end
  end
  self.top = 1
  self:select(selected)
end

---@param items any[]
function Picker:load(items)
  -- The list can arrive after another dialog replaced this one.
  if not naive.ui.is_open(self.float) then return end
  self.items, self.entries, self.loading = items, {}, false
  self.label_width, self.detail_width = 0, 0
  for _, item in ipairs(items) do
    local entry = self:entry(item)
    self.label_width = math.max(self.label_width, width(entry.label))
    self.detail_width = math.max(self.detail_width, width(entry.detail))
  end
  self:filter()
  naive.ui.redraw()
  if self.confirm_on_load then self.confirm_on_load() end
end

---@return any item Under the cursor.
function Picker:current()
  local entry = self.matches[self.selected]
  return entry and entry.item
end

---@param index integer
function Picker:select(index)
  self.selected = math.max(1, math.min(index, #self.matches))
  self.preview_top = 0
  local item = self:current()
  if item ~= self.moved_to then
    self.moved_to = item
    if item ~= nil then
      if self.opts.on_move then self.opts.on_move(item) end
    elseif self.opts.on_empty then
      self.opts.on_empty()
    end
  end
end

---@param step integer
function Picker:move(step)
  self.confirm_on_load = nil
  self:select(self.selected + step)
end

---@param step integer
function Picker:scroll_preview(step)
  if self.opts.preview_end then step = -step end
  self.preview_top = math.max(0, self.preview_top + step)
end

---@param action? Naive.SelectAction<any>
function Picker:confirm(action)
  self.confirm_on_load = nil
  local item = self:current()
  if item == nil then
    -- Preserve the requested action when the list arrives after the key.
    if self.loading then self.confirm_on_load = function() self:confirm(action) end end
    return
  end
  if not self.opts.keep_open then naive.ui.close() end
  self.on_choice(item, action)
end

function Picker:close()
  naive.ui.close()
  self.on_choice(nil)
end

---@param mode "n"|"i"
---@param keys string
---@return Naive.PickerBinding? action Bound to these keys in this picker.
function Picker:mapping(mode, keys)
  return self.bindings[mode][keys]
end

-- Append text to a line, with the matched characters in bold.
---@param line Naive.StyledLine
---@param text string
---@param entry Naive.PickerEntry
---@param offset integer Characters before this text in the searched one.
---@param style Naive.Style
---@param bold boolean
local function highlight(line, text, entry, offset, style, bold)
  if not next(entry.positions) then
    if text ~= "" then line[#line + 1] = ui.span(text, style, bold) end
    return
  end
  local chunks, matched = {}, false
  local function flush()
    if #chunks > 0 then
      line[#line + 1] = ui.span(table.concat(chunks), matched and "picker.match" or style, matched or bold)
      chunks = {}
    end
  end
  for i, char in ipairs(fuzzy.chars(text)) do
    local hit = entry.positions[offset + i] == true
    if hit ~= matched then flush() end
    chunks[#chunks + 1], matched = char, hit
  end
  flush()
end

---@param entry Naive.PickerEntry
---@param selected boolean
---@param columns integer
---@param label_width integer
---@param stacked? boolean
---@return Naive.StyledLine
function M.row(entry, selected, columns, label_width, stacked)
  ---@type Naive.StyledLine
  local line = {
    ui.span((selected and "▌" or " ") .. (stacked and " " or ""), "accent"),
    entry.icon, ui.span(" "),
  }
  line.background = selected and "picker.selected" or nil
  local room = math.max(0, columns - (stacked and 5 or 3))
  local shows_detail = not stacked and entry.detail ~= "" and room >= 42
  local label = naive.str.truncate(entry.label, shows_detail and label_width or room)
  highlight(line, label, entry, 0, "text", selected)
  if shows_detail then
    line[#line + 1] = ui.span(string.rep(" ", label_width - width(label) + 2))
    -- The end of a path identifies it. Other text reads from its start.
    local from = entry.detail:find("^[~/]") and "start" or "end"
    local detail = naive.str.truncate(entry.detail, room - label_width - 2, from)
    -- Positions no longer line up once the start is gone.
    local offset = detail:sub(1, 1) == entry.detail:sub(1, 1)
      and entry.label_len + 1 or math.maxinteger // 2
    highlight(line, detail, entry, offset, "muted", false)
  end
  return line
end

---@param entry Naive.PickerEntry
---@param selected boolean
---@param columns integer
---@return Naive.StyledLine
local function detail_row(entry, selected, columns)
  ---@type Naive.StyledLine
  local line = { ui.span(selected and "▌   " or "    ", "accent") }
  line.background = selected and "picker.selected" or nil
  local detail = naive.str.truncate(entry.detail, math.max(0, columns - 5))
  highlight(line, detail, entry, entry.label_len + 1, "muted", false)
  return line
end

---@param editing boolean
---@param columns integer
---@return Naive.Line
function Picker:footer(editing, columns)
  local opts, keys = self.opts, self.bindings[editing and "i" or "n"]
  local hints = {}
  if keys["<CR>"] == "confirm" then
    hints[1] = { "Enter", opts.action or "select" }
  end
  for _, action in ipairs(opts.actions or {}) do
    if keys[action.key] == action then
      local key = action.key:gsub("^<C%-(.+)>$", "Ctrl-%1")
      hints[#hints + 1] = { key, action.desc }
    end
  end
  -- Shorten control chords before dropping actions on narrow screens.
  local used = 0
  for _, hint in ipairs(hints) do used = used + width(hint[1]) + width(hint[2]) + 3 end
  if used > columns then
    for _, hint in ipairs(hints) do hint[1] = hint[1]:gsub("^Ctrl%-(.)$", "^%1") end
  end
  if editing then
    local escape = keys["<Esc>"]
    if not escape then
      hints[#hints + 1] = { "Esc", "normal" }
    elseif escape == "close" then
      hints[#hints + 1] = { "Esc", "close" }
    end
  else
    if not keys["i"] then hints[#hints + 1] = { "i", "filter" } end
    if keys["q"] == "close" then
      hints[#hints + 1] = { "q", "close" }
    elseif keys["<Esc>"] == "close" then
      hints[#hints + 1] = { "Esc", "close" }
    end
  end
  local footer = {}
  local room = columns
  for _, hint in ipairs(hints) do
    room = room - width(hint[1]) - width(hint[2]) - 3
    if room < 0 then break end
    footer[#footer + 1] = ui.span(" " .. hint[1], "text")
    footer[#footer + 1] = ui.span(" " .. hint[2] .. " ", "muted")
  end
  return footer
end

---@param ctx Naive.FloatContext
---@return Naive.FloatView
function Picker:render(ctx)
  local opts, editing = self.opts, ctx.mode == "insert"
  ---@cast ctx Naive.PickerContext
  ctx.total, ctx.loading, ctx.preview = #self.items, self.loading, opts.preview ~= nil
  ctx.expanded = opts.expanded == true
  ctx.max_width, ctx.max_height = opts.max_width, opts.max_height
  local bounds = M.layout(ctx)
  local dialog_width = math.max(3, math.min(ctx.width, ui.cells(bounds.width, ctx.width)))
  local dialog_height = math.max(3, math.min(ctx.height, ui.cells(bounds.height, ctx.height)))
  local style = editing and "accent" or "info"
  local side, below = bounds.preview == "right", bounds.preview == "below"
  local size = ui.cells(bounds.preview_size or 0, side and dialog_width or dialog_height)
  local columns = dialog_width - (side and size or 0) - 2
  local available = dialog_height - (below and size or 0) - 4
  local stacked = ctx.expanded and available >= 2
  local row_height = stacked and 2 or 1
  self.page = math.max(1, available // row_height)
  self.top = math.max(1, math.min(self.top, self.selected, #self.matches - self.page + 1))
  self.top = math.max(self.top, self.selected - self.page + 1)

  ---@type Naive.Lines
  local rows = {}
  -- Leave the label whatever a short detail does not need.
  local share = math.max((columns - 3) * 9 // 20, columns - 5 - self.detail_width)
  local label_width = math.min(self.label_width, share)
  for i = self.top, math.min(#self.matches, self.top + self.page - 1) do
    local entry, selected = self.matches[i], i == self.selected
    rows[#rows + 1] = M.row(entry, selected, columns, label_width, stacked)
    if stacked then rows[#rows + 1] = detail_row(entry, selected, columns) end
  end
  if #rows == 0 then
    rows = { { ui.span("   " .. (self.loading and "Loading…" or opts.empty or "No matches."), "muted") } }
  end

  local prompt = opts.prompt or "Select"
  local title = { ui.span(" " .. (opts.header or prompt) .. " ", "picker.title", true) }
  local count = (" %d/%d "):format(#self.matches, #self.items)
  if self.loading then count = " … " end
  if opts.header and opts.header ~= prompt
      and width(opts.header) + width(prompt) + width(count) + 6 <= columns then
    title[2] = ui.span("· " .. prompt .. " ", "muted")
  end
  local list = ui.frame {
    ui.column {
      ui.row {
        ui.text({ { ui.span(" ❯ ", style, true) } }, { width = 3 }),
        ui.field { placeholder = opts.placeholder or "Filter…" },
        height = 1,
      },
      ui.rule(),
      ui.text(rows, {
        on_click = function(row)
          if row > #rows then return end
          local index = self.top + (row - 1) // row_height
          if not self.matches[index] then return end
          self:select(index)
          self:confirm()
        end,
        on_scroll = function(step) self:move(step) end,
      }),
    },
    title = title, status = { ui.span(count, "muted") }, footer = self:footer(editing, columns), style = style,
  }
  local view = list
  if side or below then
    local item = self:current()
    local inner = math.max(1, (side and size or dialog_width) - 4)
    self.preview_page = math.max(1, (side and dialog_height or size) - 2)
    local lines = item ~= nil and opts.preview and opts.preview(item, { width = inner, height = self.preview_page }) or ""
    -- Each line takes at least one row. Only measure wrapping if it can
    -- change the scroll offset or the hint in the expanded footer.
    local overflow = type(lines) == "table" and math.max(0, #lines - self.preview_page) or 0
    if overflow < self.preview_top or (ctx.expanded and overflow <= 0) then
      overflow = M.overflow(lines, inner, self.preview_page)
      self.preview_top = math.min(self.preview_top, overflow)
    end
    local heading = "Preview"
    local scroll_hint
    if ctx.expanded and item ~= nil then
      heading = naive.str.truncate(self.matches[self.selected].label, inner)
      local mode = editing and "i" or "n"
      if overflow > 0 and self:mapping(mode, "<C-b>") == "preview_up"
          and self:mapping(mode, "<C-f>") == "preview_down" then
        scroll_hint = { ui.span(" Ctrl-b/f", "text"), ui.span(" scroll ", "muted") }
      end
    end
    local preview = ui.frame {
      ui.row {
        ui.text("", { width = 1 }),
        ui.text(lines, {
          wrap = true, offset = self.preview_top, from_end = opts.preview_end,
          on_scroll = function(step) self:scroll_preview(step * 3) end,
        }),
        ui.text("", { width = 1 }),
      },
      title = { ui.span(" " .. heading .. " ", ctx.expanded and "info" or "muted", ctx.expanded) },
      footer = scroll_hint, style = "muted",
    }
    if side then
      preview.width = size
      view = ui.row { list, preview }
    else
      preview.height = size
      view = ui.column { list, preview }
    end
  end
  return { x = bounds.x, y = bounds.y, width = dialog_width, height = dialog_height, view = view }
end

---At most this many rows do not fit in the preview. Wrapping by words wastes
---some cells, and the host stops at the exact edge.
---@param lines Naive.Lines
---@param columns integer
---@param page integer
---@return integer
function M.overflow(lines, columns, page)
  local rows = 0
  columns = math.max(1, columns * 2 // 3)
  ---@param cells integer
  local function add(cells) rows = rows + math.max(1, (cells + columns - 1) // columns) end
  if type(lines) == "string" then
    for line in (lines .. "\n"):gmatch("(.-)\n") do add(width(line)) end
  else
    for _, line in ipairs(lines) do
      local cells = type(line) == "string" and width(line) or 0
      if type(line) == "table" then
        for _, span in ipairs(line) do cells = cells + width(span.text) end
      end
      add(cells)
    end
  end
  return math.max(0, rows - page)
end

---@param picker Naive.Picker
---@param mode "n"|"i"
---@return table<string, fun()>
local function bind(picker, mode)
  -- The footer and input handlers use the same resolved bindings.
  local keys = picker.bindings[mode]
  for key, action in pairs(M.keys[mode]) do keys[key] = action end
  for _, action in ipairs(picker.opts.actions or {}) do keys[action.key] = action end
  local custom = picker.opts.keys and picker.opts.keys[mode] or {}
  for key, action in pairs(custom) do keys[key] = action end

  ---@type table<string, fun()>
  local bound = {}
  for key, action in pairs(keys) do
    if type(action) == "table" then
      bound[key] = function() picker:confirm(action) end
    elseif action then
      local run = type(action) == "string" and M.actions[action] or action
      assert(type(run) == "function", "unknown picker action: " .. tostring(action))
      bound[key] = function() run(picker) end
    end
  end
  return bound
end

---@generic T
---@param items T[]|fun(done: fun(items: T[]))
---@param opts? Naive.SelectOptions<T>
---@param on_choice fun(item: T?, action?: Naive.SelectAction<T>)
---@return Naive.Picker
local function start(items, opts, on_choice)
  ---@type Naive.Picker
  local picker = setmetatable({
    opts = opts or {}, on_choice = on_choice, bindings = { i = {}, n = {} },
    items = {}, entries = {}, matches = {}, query = "",
    selected = 1, top = 1, page = 1, preview_top = 0, preview_page = 1,
    label_width = 0, detail_width = 0, loading = true,
  }, Picker)
  picker.float = {
    render = function(ctx) return picker:render(ctx) end,
    keys = { n = bind(picker, "n"), i = bind(picker, "i") },
    on_change = function(query)
      picker.query, picker.confirm_on_load = query, nil
      picker:filter()
    end,
    on_close = function() on_choice(nil) end,
  }
  naive.ui.float(picker.float)
  if type(items) == "function" then
    items(function(loaded) picker:load(loaded) end)
  else
    picker:load(items)
  end
  return picker
end

---@generic T
---@param items T[]|fun(done: fun(items: T[]))
---@param opts Naive.SelectOptions<T>?
---@param on_choice fun(item: T?)
---@return Naive.Picker
function M.open(items, opts, on_choice)
  return start(items, opts, function(item, action)
    if action then action.run(item) else on_choice(item) end
  end)
end

-- Resume the caller before running an action so it can yield or report errors.
---@generic T
---@param items T[]|fun(done: fun(items: T[]))
---@param opts Naive.SelectOptions<T>?
---@return T?
function M.wait(items, opts)
  assert(not (opts and opts.keep_open), "keep_open needs a choice callback")
  local item, action = require("naive.task").wait(function(done)
    local spec = start(items, opts, done).float
    return function()
      if naive.ui.is_open(spec) then naive.ui.close() end
    end
  end)
  if action then
    action.run(item)
    return nil
  end
  return item
end

return M
