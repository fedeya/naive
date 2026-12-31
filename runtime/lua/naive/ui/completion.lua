local ui = naive.ui

local M = {}
local Menu = {}
Menu.__index = Menu

local function clean_line(text)
  return (text or ""):gsub("%c", " ")
end

local function clean_replacement(text)
  return (text or ""):gsub("%c", function(c)
    return (c == "\n" or c == "\t") and c or " "
  end)
end

local function normalize_items(items)
  local out = {}
  if type(items) ~= "table" then
    return out
  end
  for _, item in ipairs(items) do
    if type(item) == "table" and type(item.text) == "string" then
      local replacement = clean_replacement(item.text)
      out[#out + 1] = {
        text = replacement,
        label = clean_line(item.label or replacement),
        detail = clean_line(item.detail),
      }
    end
  end
  return out
end

local function normalize_hint(hint)
  if type(hint) == "string" and hint ~= "" then
    return { ui.span(clean_line(hint), "muted") }
  elseif type(hint) == "table" and #hint > 0 then
    return hint
  end
  return nil
end

local function hint_line(selected, total, width)
  local count = ("  %d/%d"):format(selected, total)
  local full = count .. "   ↑↓ select   Tab complete   Esc close"
  if naive.str.width(full) <= width then
    return full
  end
  local medium = count .. "   Tab complete   Esc close"
  if naive.str.width(medium) <= width then
    return medium
  end
  return naive.str.truncate(count, width)
end

---@param opts? {max_rows?: integer}
function M.new(opts)
  opts = opts or {}
  local self = setmetatable({
    max_rows = opts.max_rows or 6,
    key = nil,
    text = nil,
    items = {},
    hint = nil,
    selected = 1,
    top = 1,
    on_accept = nil,
    closed = false,
  }, Menu)
  if naive.role ~= "daemon" and ui.float then
    self._remove = ui.float {
      focusable = false,
      render = function(ctx)
        return self:render(ctx)
      end,
    }
  end
  return self
end

function Menu:close()
  if self.closed then
    return
  end
  self.closed = true
  self.items, self.hint, self.key, self.on_accept = {}, nil, nil, nil
  if self._remove then
    self._remove()
    self._remove = nil
  end
end

function Menu:choices()
  return self.items
end

function Menu:selected_index()
  return self.selected
end

function Menu:reset()
  self.selected = 1
  self.top = 1
end

function Menu:visible_bounds()
  if self.closed or not self.key or #self.items == 0 then
    return nil
  end
  local bounds = ui.pane_bounds and ui.pane_bounds(self.key) or nil
  if not bounds or not bounds.focused or bounds.y == 0 then
    return nil
  end
  local cursor = ui.draft_cursor and ui.draft_cursor() or nil
  if cursor ~= nil and self.text ~= nil and cursor ~= #self.text then
    return nil
  end
  return bounds
end

function Menu:move(step)
  if self.closed then
    return
  end
  local count = #self.items
  if count == 0 then
    return
  end
  self.selected = math.max(1, math.min(count, self.selected + step))
  ui.redraw()
end

function Menu:accept(index)
  if self.closed or not self:visible_bounds() then
    return false
  end
  local item = self.items[index or self.selected]
  if not item or not self.on_accept then
    return false
  end
  self:reset()
  if item.text ~= self.text then
    self.on_accept(item.text)
  end
  return true
end

---@param spec {key: string, text?: string, active?: boolean, complete: fun(text: string): table[]?, (string|Naive.Span[])?, on_accept: fun(text: string), insert_keys?: table<string, function>, on_submit?: fun(text: string): any}
function Menu:attach(spec)
  local insert_keys = {}
  if spec.insert_keys then
    for k, fn in pairs(spec.insert_keys) do
      insert_keys[k] = fn
    end
  end
  local on_submit = spec.on_submit
  if self.closed or not spec.active then
    return { insert_keys = next(insert_keys) and insert_keys or nil, on_submit = on_submit }
  end
  local text = spec.text or ""
  local cursor = ui.draft_cursor and ui.draft_cursor() or nil
  local at_end = cursor == nil or cursor == #text
  local items, hint = {}, nil
  if at_end and spec.complete then
    local raw_items, raw_hint = spec.complete(text)
    items = normalize_items(raw_items)
    if #items == 0 then
      hint = normalize_hint(raw_hint)
    end
  end
  if self.key ~= spec.key or self.text ~= text then
    self.selected = 1
    self.top = 1
  end
  self.key = spec.key
  self.text = text
  self.items = items
  self.hint = hint
  self.on_accept = spec.on_accept
  if #items > 0 then
    self.selected = math.max(1, math.min(self.selected, #items))
    local bounds = ui.pane_bounds and ui.pane_bounds(spec.key) or nil
    if not bounds or bounds.y > 0 then
      insert_keys["<Up>"] = function()
        self:move(-1)
      end
      insert_keys["<Down>"] = function()
        self:move(1)
      end
      insert_keys["<C-p>"] = function()
        self:move(-1)
      end
      insert_keys["<C-n>"] = function()
        self:move(1)
      end
      insert_keys["<Tab>"] = function()
        self:accept()
      end
      local submit = on_submit
      on_submit = function(draft)
        if self:visible_bounds() then
          local item = self.items[self.selected]
          if item and item.text ~= draft and item.text:gsub("%s+$", "") ~= draft then
            self:accept()
            return
          end
        end
        if submit then
          return submit(draft)
        end
      end
    end
  end
  return { insert_keys = next(insert_keys) and insert_keys or nil, on_submit = on_submit }
end

function Menu:render(ctx)
  if self.closed or ctx.dialog or naive.mode() ~= "insert" then
    self:reset()
    return nil
  end
  if ctx.keys then
    return nil
  end
  if not self.key then
    return nil
  end
  local bounds = ui.pane_bounds and ui.pane_bounds(self.key) or nil
  if not bounds or not bounds.focused then
    self:reset()
    return nil
  end
  local cursor = ui.draft_cursor and ui.draft_cursor() or nil
  if cursor ~= nil and self.text ~= nil and cursor ~= #self.text then
    self:reset()
    return nil
  end
  local count = #self.items
  if count == 0 then
    if self.hint and bounds.margin_top > 0 and bounds.width > 2 * bounds.inset then
      return {
        anchor = "top-left",
        x = bounds.x + bounds.inset,
        y = bounds.y,
        width = bounds.width - 2 * bounds.inset,
        height = 1,
        background = "base",
        view = ui.text { self.hint },
      }
    end
    return nil
  end
  local rows = math.min(self.max_rows, count, bounds.y)
  if rows == 0 then
    return nil
  end
  self.selected = math.max(1, math.min(self.selected, count))
  if self.selected < self.top then
    self.top = self.selected
  elseif self.selected > self.top + rows - 1 then
    self.top = self.selected - rows + 1
  end
  self.top = math.max(1, math.min(self.top, count - rows + 1))

  local available = math.max(1, bounds.width - 3)
  local max_label, has_detail = 0, false
  local top = self.top
  for i = 0, rows - 1 do
    local item = self.items[top + i]
    max_label = math.max(max_label, naive.str.width(item.label))
    if item.detail ~= "" then
      has_detail = true
    end
  end
  local label_cap = has_detail and math.min(max_label, available, math.max(8, available // 2))
    or math.min(max_label, available)

  local lines = {}
  for i = 0, rows - 1 do
    local index = top + i
    local item = self.items[index]
    local selected = index == self.selected
    local label = naive.str.truncate(item.label, label_cap)
    local label_w = naive.str.width(label)
    local spans = {
      ui.span("  "),
      ui.span(label, selected and "accent" or "text", true),
    }
    local rest = available - label_cap - 2
    if item.detail ~= "" and rest >= 4 then
      spans[#spans + 1] = ui.span(string.rep(" ", math.max(0, label_cap - label_w) + 2))
      spans[#spans + 1] = ui.span(naive.str.truncate(item.detail, rest), "muted")
    end
    spans.background = selected and "selected" or "popover"
    lines[#lines + 1] = spans
  end

  local menu = ui.text(lines, {
    height = rows,
    on_click = function(row)
      local index = top + row - 1
      if self.items[index] then
        self:accept(index)
      end
    end,
    on_scroll = function(step)
      self:move(step)
    end,
  })
  local show_hint = bounds.margin_top > 0
  local view = show_hint
      and ui.column {
        menu,
        ui.text({ { ui.span(hint_line(self.selected, count, bounds.width), "muted") } }, { height = 1 }),
      }
    or menu
  return {
    anchor = "top-left",
    x = bounds.x,
    y = bounds.y - rows,
    width = bounds.width,
    height = rows + (show_hint and 1 or 0),
    background = show_hint and "base" or "popover",
    view = view,
  }
end

return M
