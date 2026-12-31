local ui = require("naive.ui")
local fuzzy = naive.fuzzy
local width = naive.str.width

local M = {}

---@class Naive.PickerEntry
---@field item any
---@field label string
---@field label_len integer
---@field detail string
---@field marked boolean
---@field icon Naive.Span
---@field text string
---@field positions integer[]

---@alias Naive.PickerBinding string|Naive.PickerAction|Naive.SelectAction<any>|false

---@class Naive.Picker
---@field opts Naive.SelectOptions<any>
---@field on_choice fun(item: any, action?: Naive.SelectAction<any>)
---@field bindings table<string, table<string, Naive.PickerBinding>>
---@field items any[]
---@field ordered Naive.PickerEntry[]
---@field corpus? Naive.FuzzyCorpus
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

---Blank rows at both edges and above the hints, and every row that is not a result.
---@param ctx Naive.PickerContext
---@return integer pad, integer chrome
local function spacing(ctx)
  if ctx.height >= 20 then return 1, 7 end
  return 0, 4
end

---@param ctx Naive.PickerContext
---@param columns integer
---@return integer
local function fit_width(ctx, columns)
  return math.max(3, math.min(columns, ctx.width - 2, ctx.max_width or ctx.width))
end

---@param ctx Naive.PickerContext
---@param rows integer
---@param limit integer
---@return integer
local function fit_height(ctx, rows, limit)
  return math.max(5, math.min(rows, limit, ctx.height - 2, ctx.max_height or ctx.height))
end

---@param ctx Naive.PickerContext
---@return Naive.PickerLayout
local function standard(ctx)
  local pad, chrome = spacing(ctx)
  local rows = ctx.loading and ctx.height or math.max(1, ctx.total)
  local side = ctx.preview and ctx.width >= 100 and (not ctx.max_width or ctx.max_width >= 92)
  local below = ctx.preview and not side and ctx.height >= 26 and (not ctx.max_height or ctx.max_height >= 15)
  local cap = (side or below) and 20 or 12 + chrome
  local limit = math.max(5, math.min(ctx.max_height or cap, cap, ctx.height - 2, math.max(12, ui.cells(0.6, ctx.height))))
  local columns = side and math.min(112, ui.cells(0.92, ctx.width)) or math.min(64, ui.cells(0.84, ctx.width))
  if ctx.max_width then columns = math.min(ctx.max_width, columns) end
  local height = math.min(limit, rows + chrome)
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
    pad = pad,
  }
end

---Named layouts for `opts.preset`. Add your own or wrap one of these.
---@type table<string, fun(ctx: Naive.PickerContext): Naive.PickerLayout>
M.presets = {}

function M.presets.select(ctx)
  local pad, chrome = spacing(ctx)
  local columns = fit_width(ctx, math.max(44, math.min(54, ctx.content_width)))
  local stacked = ctx.details and ctx.content_width > columns and ctx.total * 2 + chrome <= ctx.height - 2
  local rows = math.max(1, ctx.total) * (stacked and 2 or 1)
  return {
    width = columns, height = fit_height(ctx, rows + chrome, 12 + chrome),
    pad = pad, stacked = stacked, details = true,
  }
end

function M.presets.dropdown(ctx)
  local pad, chrome = spacing(ctx)
  local y = ctx.height // 6
  local rows = ctx.loading and 14 or math.max(1, math.min(14, ctx.total * (ctx.expanded and 2 or 1)))
  local room = fit_height(ctx, ctx.height, ctx.height - y - 1)
  local below = ctx.preview and room - chrome - 7 >= math.min(rows, 8)
  return {
    y = y, width = fit_width(ctx, math.min(70, ui.cells(0.84, ctx.width))),
    height = math.max(5, math.min(rows + chrome + (below and 7 or 0), room)),
    preview = below and "below" or nil, preview_size = below and 7 + pad or nil, pad = pad,
  }
end

function M.presets.wide(ctx)
  local pad = spacing(ctx)
  local side = ctx.preview and ctx.width >= 100 and (not ctx.max_width or ctx.max_width >= 88)
  local columns = fit_width(ctx, math.min(180, ui.cells(side and 0.88 or 0.92, ctx.width)))
  local height = fit_height(ctx, ui.cells(ctx.height >= 30 and 0.8 or 0.85, ctx.height), 48)
  local placement, size
  if side then
    placement, size = "right", 0.6
  elseif ctx.preview and height >= 12 then
    local list = height - 2 * pad - 4
    local row = ctx.expanded and 2 or 1
    local rows = math.max(1, ctx.total) * row
    if height >= 18 or rows + 5 <= list then
      placement, size = "below", list - math.min(rows, list // (2 * row) * row)
    end
  end
  return { width = columns, height = height, preview = placement, preview_size = size, pad = pad }
end

function M.presets.ivy(ctx)
  local pad, chrome = spacing(ctx)
  local columns = math.max(3, math.min(ctx.width, ctx.max_width or ctx.width))
  local side = ctx.preview and ctx.width >= 100 and columns >= 88
  return {
    anchor = "bottom-left", x = 0, y = 1, width = columns,
    height = fit_height(ctx, math.max(chrome + 3, ui.cells(0.4, ctx.height)), ctx.height),
    preview = side and "right" or nil, preview_size = side and 0.6 or nil, pad = pad,
  }
end

function M.presets.corner(ctx)
  local pad, chrome = spacing(ctx)
  local rows = ctx.loading and 14 or math.max(1, ctx.total)
  return {
    anchor = "top-right", x = 2, y = 1, dim = false, background = "popover", details = true,
    width = fit_width(ctx, math.max(34, math.min(40, ctx.content_width))),
    height = fit_height(ctx, rows + chrome, ctx.height - 3),
    pad = pad,
  }
end

---Every picker goes through this function. Replace it to change them all.
---@param ctx Naive.PickerContext
---@return Naive.PickerLayout
function M.layout(ctx)
  local preset = ctx.preset or ctx.expanded and "wide"
  if not preset then return standard(ctx) end
  local layout = type(preset) == "function" and preset or M.presets[preset]
  return assert(layout, "Unknown picker preset " .. tostring(preset))(ctx)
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
      text = self.opts.search_detail and detail and label .. " " .. detail or label,
      positions = {},
    }
    self.entries[item] = entry
  end
  return entry
end

function Picker:filter()
  local opts, query = self.opts, self.query
  local custom = opts.filter and opts.filter(self.items, query)
  local matches = {}
  if custom then
    local search_opts = { paths = opts.paths == true, case = "ignore", positions = true }
    for _, item in ipairs(custom) do
      local entry = self:entry(item)
      if query ~= "" then
        local _, positions = fuzzy.match(entry.text, query, search_opts)
        entry.positions = positions or {}
      else
        entry.positions = {}
      end
      matches[#matches + 1] = entry
    end
  elseif query == "" or not self.corpus then
    for i, entry in ipairs(self.ordered) do
      entry.positions = {}
      matches[i] = entry
    end
  else
    local hits = self.corpus:search(query, { positions = true })
    for i, hit in ipairs(hits) do
      local entry = self.ordered[hit.index]
      entry.positions = hit.positions or {}
      matches[i] = entry
    end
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
  if not naive.ui.is_open(self.float) then return end
  self.items, self.entries, self.loading = items, {}, false
  self.ordered = {}
  self.label_width, self.detail_width = 0, 0
  local texts = {}
  for i, item in ipairs(items) do
    local entry = self:entry(item)
    self.ordered[i] = entry
    texts[i] = entry.text
    self.label_width = math.max(self.label_width, width(entry.label))
    self.detail_width = math.max(self.detail_width, width(entry.detail))
  end
  self.corpus = #texts > 0 and fuzzy.new(texts, { paths = self.opts.paths == true, case = "ignore" }) or nil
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

---@param line Naive.StyledLine
---@param text string
---@param entry Naive.PickerEntry
---@param offset integer Characters before this text in the searched one.
---@param style Naive.Style
---@param bold boolean
local function highlight(line, text, entry, offset, style, bold)
  local positions = entry.positions
  if #positions == 0 then
    if text ~= "" then line[#line + 1] = ui.span(text, style, bold) end
    return
  end
  local cursor, count = 1, #positions
  while cursor <= count and positions[cursor] <= offset do
    cursor = cursor + 1
  end
  if cursor > count then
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
  local index = 0
  local function step(char)
    index = index + 1
    local target = offset + index
    local hit = cursor <= count and positions[cursor] == target
    if hit then cursor = cursor + 1 end
    if hit ~= matched then flush() end
    chunks[#chunks + 1], matched = char, hit
  end
  if not text:find("[\128-\255]") or not utf8.len(text) then
    for i = 1, #text do step(text:sub(i, i)) end
  else
    for _, code in utf8.codes(text) do step(utf8.char(code)) end
  end
  flush()
end

---@param entry Naive.PickerEntry
---@param selected boolean
---@param columns integer
---@param label_width integer
---@param stacked? boolean
---@param details? boolean Show the detail however narrow the list is.
---@return Naive.StyledLine
function M.row(entry, selected, columns, label_width, stacked, details)
  ---@type Naive.StyledLine
  local line = {
    ui.span(" "), entry.icon, ui.span(" "),
  }
  line.background = selected and "picker.selected" or nil
  local room = math.max(0, columns - 4)
  local shows_detail = not stacked and entry.detail ~= ""
    and (details or room >= 42)
  local label = naive.str.truncate(entry.label, shows_detail and label_width or room)
  highlight(line, label, entry, 0, "text", selected)
  if shows_detail then
    line[#line + 1] = ui.span(string.rep(" ", label_width - width(label) + 2))
    local from = entry.detail:find("^[~/]") and "start" or "end"
    local detail = naive.str.truncate(entry.detail, room - label_width - 2, from)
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
  local line = { ui.span("   ") }
  line.background = selected and "picker.selected" or nil
  local detail = naive.str.truncate(entry.detail, math.max(0, columns - 4))
  highlight(line, detail, entry, entry.label_len + 1, "muted", false)
  return line
end

---@param editing boolean
---@return Naive.CardHint[]
function Picker:hints(editing)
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
  return hints
end

---@param ctx Naive.FloatContext
---@return Naive.FloatView
function Picker:render(ctx)
  local opts, editing = self.opts, ctx.mode == "insert"
  ---@cast ctx Naive.PickerContext
  ctx.total, ctx.loading, ctx.preview = #self.items, self.loading, opts.preview ~= nil
  ctx.expanded = opts.expanded == true
  ctx.max_width, ctx.max_height = opts.max_width, opts.max_height
  ctx.preset, ctx.details = opts.preset, self.detail_width > 0
  local prompt = opts.prompt or "Select"
  local count = self.loading and "…" or ("%d/%d"):format(#self.matches, #self.items)
  local subtitle = opts.header and opts.header ~= prompt and prompt or nil
  local counter = self.loading and count or ("%d/%d"):format(#self.items, #self.items)
  local heading_width = width(opts.header or prompt) + (subtitle and width(subtitle) + 3 or 0) + width(counter) + 6
  local row_width = self.label_width + (ctx.details and self.detail_width + 2 or 0) + 6
  ctx.content_width = math.max(heading_width, row_width)
  local bounds = M.layout(ctx)
  local dialog_width = math.max(3, math.min(ctx.width, ui.cells(bounds.width, ctx.width)))
  local dialog_height = math.max(3, math.min(ctx.height, ui.cells(bounds.height, ctx.height)))
  local style = editing and "accent" or "info"
  local side, below = bounds.preview == "right", bounds.preview == "below"
  local size = ui.cells(bounds.preview_size or 0, side and dialog_width or dialog_height)
  local pad = math.min(bounds.pad or 0, (dialog_height - 3) // 2)
  local columns = dialog_width - (side and size or 0) - 2
  local stacked = bounds.stacked
  if stacked == nil then stacked = ctx.expanded end
  local function results(space)
    return dialog_height - 2 * space - (below and size or math.min(space, 1)) - 4
  end
  local wanted = (self.loading and 3 or math.max(1, math.min(3, #self.items))) * (stacked and 2 or 1)
  if results(pad) < wanted then pad = 0 end
  local height, available = dialog_height - 2 * pad, results(pad)
  local gap = pad > 0 and 1 or 0
  stacked = stacked and available >= 2
  local row_height = stacked and 2 or 1
  self.page = math.max(1, available // row_height)
  self.top = math.max(1, math.min(self.top, self.selected, #self.matches - self.page + 1))
  self.top = math.max(self.top, self.selected - self.page + 1)

  ---@type Naive.Lines
  local rows = {}
  local share = math.max((columns - 4) * 9 // 20, columns - 6 - self.detail_width)
  local label_width = math.min(self.label_width, share)
  local details = bounds.details or (opts.preset == "wide" and label_width == self.label_width)
  for i = self.top, math.min(#self.matches, self.top + self.page - 1) do
    local entry, selected = self.matches[i], i == self.selected
    rows[#rows + 1] = M.row(entry, selected, columns, label_width, stacked, details)
    if stacked then rows[#rows + 1] = detail_row(entry, selected, columns) end
  end
  if #rows == 0 then
    rows = { { ui.span("   " .. (self.loading and "Loading…" or opts.empty or "No matches."), "muted") } }
  end

  local title = { ui.span(opts.header or prompt, "picker.title", true) }
  local room = subtitle and columns + 2 - heading_width + width(subtitle) or 0
  if room >= math.min(12, width(subtitle or "")) and subtitle then
    title[2] = ui.span(" · " .. naive.str.truncate(subtitle, room, subtitle:find("^[~/]") and "start" or "end"), "muted")
  end
  local hints = self:hints(editing)
  local boxed = ui.card.border ~= "none"
  local list = ui.card {
    width = dialog_width - (side and size or 0), pad = below and { pad, 0 } or pad,
    title = title, status = count, hints = not below and hints or nil,
    footer = below and { ui.span(("─"):rep(boxed and 0 or dialog_width - 2), "line") } or nil,
    ui.column {
      ui.row {
        ui.text({ { ui.span(" ❯ ", style, true) } }, { width = 3 }),
        ui.field { placeholder = naive.str.truncate(opts.placeholder or "Filter…", math.max(1, columns - 4)) },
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
      ui.text("", { height = below and 0 or gap }),
    },
  }
  ---@type Naive.Node
  local view = list
  if side or below then
    local item = self:current()
    local inner = math.max(1, (side and size or dialog_width) - 4)
    self.preview_page = math.max(1, (side and height or size) - 2 - gap)
    local lines = item ~= nil and opts.preview and opts.preview(item, { width = inner, height = self.preview_page }) or ""
    local overflow = type(lines) == "table" and math.max(0, #lines - self.preview_page) or 0
    if overflow < self.preview_top or overflow <= 0 then
      overflow = M.overflow(lines, inner, self.preview_page)
      self.preview_top = math.min(self.preview_top, overflow)
    end
    local heading, scroll = ui.span("Preview", "muted"), nil
    if item ~= nil then
      heading = ui.span(naive.str.truncate(self.matches[self.selected].label, inner), "text", true)
      local mode = editing and "i" or "n"
      if overflow > 0 and self:mapping(mode, "<C-b>") == "preview_up"
          and self:mapping(mode, "<C-f>") == "preview_down" then
        scroll = { "Ctrl-b/f", "scroll" }
      end
    end
    local content = ui.column {
      ui.text(lines, {
        wrap = true, offset = self.preview_top, from_end = opts.preview_end,
        on_scroll = function(step) self:scroll_preview(step * 3) end,
      }),
      ui.text("", { height = gap }),
    }
    if side and boxed then
      view = ui.row {
        list,
        ui.card { width = size, pad = pad, inset = true, title = { heading }, hints = { scroll }, content },
      }
    elseif side then
      local divider = {}
      for i = 1, height - 2 do divider[i] = { ui.span("│", "line") } end
      local blank = ui.text("", { height = 1 + pad })
      view = ui.row {
        list,
        ui.column { blank, ui.text(divider), blank, width = 1 },
        ui.card {
          width = size - 1, margin = 1, pad = pad, title = { heading }, hints = { scroll },
          ui.row { content, ui.text("", { width = 1 }) },
        },
      }
    else
      if scroll then table.insert(hints, math.max(1, #hints), scroll) end
      view = ui.column {
        list,
        ui.card {
          width = dialog_width, height = size + pad, pad = { 0, pad },
          title = { heading }, hints = hints, inset = true, content,
        },
      }
    end
  end
  return {
    x = bounds.x, y = bounds.y, anchor = bounds.anchor, dim = bounds.dim, background = bounds.background,
    width = dialog_width, height = dialog_height, view = view,
  }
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
    items = {}, ordered = {}, entries = {}, matches = {}, query = "",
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
