local conversation = require("naive.conversation")
local picker_ui = require("naive.ui.picker")

local M = {}

M.max_lists = 10
---@type Naive.Topic<{list?: Naive.QuickfixList, stack_index: integer, stack_count: integer}>
M.changed = naive.stream.new { name = "quickfix.changed", deferred = true }

---@class Naive.QuickfixItem: Naive.Location
---@field text? string

---@class Naive.QuickfixList
---@field title string
---@field items Naive.QuickfixItem[]
---@field index integer

---@type Naive.QuickfixList[]
local stack = {}
local stack_index = 0
local open_float

---@return Naive.QuickfixList?
local function current_list()
  return stack[stack_index]
end

local function emit_changed()
  local list = current_list()
  M.changed:emit {
    list = list,
    stack_index = stack_index,
    stack_count = #stack,
  }
end

---@param loc Naive.Location
---@return Naive.Session?
local function resolve_session(loc)
  if loc.uuid then
    local found = naive.sessions.list({ uuid = loc.uuid })[1]
    if found then
      return found
    end
  end
  if loc.session then
    return naive.sessions.list({ id = loc.session })[1]
  end
end

---@param count? integer|Naive.DocumentAction
---@return integer
local function steps_of(count)
  local steps = type(count) == "number" and count or (type(count) == "table" and count.count) or 1
  return math.max(1, math.floor(steps))
end

---@param items Naive.QuickfixItem[]
---@return Naive.QuickfixItem[]
local function copy_items(items)
  local out = {}
  for _, item in ipairs(items or {}) do
    if type(item) == "table" then
      out[#out + 1] = item
    end
  end
  return out
end

---Set, replace or append items on the quickfix stack.
---@param items Naive.QuickfixItem[]
---@param opts? {title?: string, action?: "new"|"replace"|"append", index?: integer}
---@return Naive.QuickfixList
function M.set(items, opts)
  opts = opts or {}
  local action = opts.action or "new"
  local copied = copy_items(items)
  local list

  if action == "append" and stack[stack_index] then
    list = stack[stack_index]
    for _, item in ipairs(copied) do
      list.items[#list.items + 1] = item
    end
    if opts.title then
      list.title = opts.title
    end
  elseif action == "replace" and stack[stack_index] then
    list = stack[stack_index]
    list.items = copied
    if opts.title ~= nil then
      list.title = opts.title
    end
    list.index = math.min(list.index, #list.items)
  else
    for i = #stack, stack_index + 1, -1 do
      stack[i] = nil
    end
    list = {
      title = opts.title or "Quickfix",
      items = copied,
      index = 0,
    }
    stack[#stack + 1] = list
    if #stack > M.max_lists then
      table.remove(stack, 1)
    end
    stack_index = #stack
  end

  if opts.index ~= nil then
    list.index = math.max(0, math.min(opts.index, #list.items))
  end
  emit_changed()
  return list
end

---Return the current quickfix list, or the list at stack position `which`.
---@param which? integer
---@return Naive.QuickfixList?
function M.get(which)
  if which ~= nil then
    return stack[which]
  end
  return current_list()
end

---Return the stack of quickfix lists and the active 1-based stack index.
---@return Naive.QuickfixList[] lists
---@return integer index
function M.history()
  local copy = {}
  for i, list in ipairs(stack) do
    copy[i] = list
  end
  return copy, stack_index
end

---@param list Naive.QuickfixList
---@param start integer
---@param step integer
---@param count integer
---@return integer?
local function find_valid(list, start, step, count)
  local found
  local remaining = count
  local i = start
  while i >= 1 and i <= #list.items do
    if naive.locations.valid(list.items[i]) then
      found = i
      remaining = remaining - 1
      if remaining == 0 then
        return found
      end
    end
    i = i + step
  end
  return found
end

---@param list Naive.QuickfixList
---@param target integer
---@return boolean
local function land(list, target)
  local item = list.items[target]
  if not item or not naive.locations.valid(item) then
    naive.notify("Quickfix item no longer exists")
    return false
  end
  naive.locations.mark()
  if not naive.locations.jump(item) then
    naive.notify("Quickfix item no longer exists")
    return false
  end
  list.index = target
  local label = naive.locations.describe(item)
  naive.notify(("(%d/%d) %s"):format(target, #list.items, label))
  emit_changed()
  return true
end

---Jump to item `target` (1-based, defaulting to the current item or 1).
---@param target? integer
---@return boolean
function M.jump(target)
  local list = current_list()
  if not list or #list.items == 0 then
    naive.notify("Quickfix is empty")
    return false
  end
  local index = target or (list.index > 0 and list.index or 1)
  if type(index) ~= "number" or index < 1 or index > #list.items then
    naive.notify("Quickfix item out of range")
    return false
  end
  return land(list, math.floor(index))
end

---Jump to the next valid quickfix item.
---@param count? integer|Naive.DocumentAction
---@return boolean
function M.next(count)
  local list = current_list()
  if not list or #list.items == 0 then
    naive.notify("Quickfix is empty")
    return false
  end
  local steps = steps_of(count)
  local start = list.index + 1
  local target = find_valid(list, start, 1, steps)
  if not target then
    naive.notify("At last quickfix item")
    return false
  end
  return land(list, target)
end

---Jump to the previous valid quickfix item.
---@param count? integer|Naive.DocumentAction
---@return boolean
function M.previous(count)
  local list = current_list()
  if not list or #list.items == 0 then
    naive.notify("Quickfix is empty")
    return false
  end
  local steps = steps_of(count)
  local start = list.index > 0 and (list.index - 1) or #list.items
  local target = find_valid(list, start, -1, steps)
  if not target then
    naive.notify("At first quickfix item")
    return false
  end
  return land(list, target)
end

---Jump to the first valid quickfix item.
---@return boolean
function M.first()
  local list = current_list()
  if not list or #list.items == 0 then
    naive.notify("Quickfix is empty")
    return false
  end
  local target = find_valid(list, 1, 1, 1)
  if not target then
    naive.notify("No valid quickfix items")
    return false
  end
  return land(list, target)
end

---Jump to the last valid quickfix item.
---@return boolean
function M.last()
  local list = current_list()
  if not list or #list.items == 0 then
    naive.notify("Quickfix is empty")
    return false
  end
  local target = find_valid(list, #list.items, -1, 1)
  if not target then
    naive.notify("No valid quickfix items")
    return false
  end
  return land(list, target)
end

---@param list Naive.QuickfixList
local function announce_list(list)
  local noun = #list.items == 1 and "item" or "items"
  naive.notify(("(%d/%d) %s · %d %s"):format(stack_index, #stack, list.title, #list.items, noun))
end

---Switch to an older quickfix list in the stack.
---@param count? integer|Naive.DocumentAction
---@return boolean
function M.older(count)
  if stack_index <= 1 then
    naive.notify("At oldest quickfix list")
    return false
  end
  stack_index = math.max(1, stack_index - steps_of(count))
  announce_list(stack[stack_index])
  emit_changed()
  return true
end

---Switch to a newer quickfix list in the stack.
---@param count? integer|Naive.DocumentAction
---@return boolean
function M.newer(count)
  if stack_index == 0 or stack_index >= #stack then
    naive.notify("At newest quickfix list")
    return false
  end
  stack_index = math.min(#stack, stack_index + steps_of(count))
  announce_list(stack[stack_index])
  emit_changed()
  return true
end

---Remove an item from the current quickfix list.
---@param index? integer Defaults to the current item.
---@return boolean
function M.remove(index)
  local list = current_list()
  if not list or #list.items == 0 then
    return false
  end
  local target = index or list.index
  if type(target) ~= "number" or target < 1 or target > #list.items then
    return false
  end
  table.remove(list.items, target)
  if list.index > #list.items then
    list.index = #list.items
  elseif list.index > target then
    list.index = list.index - 1
  end
  emit_changed()
  return true
end

---Clear the current quickfix list, or the entire stack when `all` is true.
---@param all? boolean
function M.clear(all)
  if all or #stack <= 1 then
    stack = {}
    stack_index = 0
  else
    stack[stack_index].items = {}
    stack[stack_index].index = 0
  end
  emit_changed()
end

---Run a callback over each valid item in the current quickfix list.
---@param fn fun(item: Naive.QuickfixItem, index: integer, session?: Naive.Session)
---@return integer ran
function M.each(fn)
  assert(type(fn) == "function", "expected a callback")
  local list = current_list()
  if not list or #list.items == 0 then
    naive.notify("Quickfix is empty")
    return 0
  end
  local ran = 0
  for i, item in ipairs(list.items) do
    if naive.locations.valid(item) then
      fn(item, i, resolve_session(item))
      ran = ran + 1
    end
  end
  return ran
end

---Run Lua code for each valid quickfix item (`item`, `index`, `session` in scope).
---@param code string
---@return integer ran
function M.run(code)
  local list = current_list()
  if not list or #list.items == 0 then
    naive.notify("Quickfix is empty")
    return 0
  end
  local chunk, err = load("local item, index, session = ...\n" .. code, "=cdo", "t", _G)
  if not chunk then
    naive.notify("cdo · " .. tostring(err))
    return 0
  end
  local ran = 0
  for i, item in ipairs(list.items) do
    if naive.locations.valid(item) then
      local ok, failure = pcall(chunk, item, i, resolve_session(item))
      if not ok then
        naive.notify(("cdo #%d · %s"):format(i, tostring(failure)))
        return ran
      end
      ran = ran + 1
    end
  end
  local noun = ran == 1 and "item" or "items"
  naive.notify(("Ran on %d %s"):format(ran, noun))
  return ran
end

---Handler for `:cc [n]`.
---@param args? string
function M.command_cc(args)
  if not args or not args:find("%S") then
    return M.jump()
  end
  local n = tonumber(args:match("^%s*(%d+)%s*$"))
  if not n then
    return naive.notify("Usage: :cc [number]")
  end
  M.jump(n)
end

---Close the quickfix drawer if it is open.
function M.close()
  if open_float and naive.ui.is_open(open_float) then
    naive.ui.close()
  end
  open_float = nil
end

---Open the quickfix list in a bottom drawer.
function M.open()
  local list = current_list()
  if not list or #list.items == 0 then
    return naive.notify("Quickfix is empty")
  end
  local rows = {}
  for i, item in ipairs(list.items) do
    rows[#rows + 1] = { index = i, item = item }
  end
  local header = #stack > 1 and ("Quickfix [%d/%d]"):format(stack_index, #stack) or "Quickfix"
  local prompt = list.title ~= "" and list.title ~= "Quickfix" and list.title or header

  local function switch(step)
    local next_index = stack_index + step
    if next_index < 1 then
      return naive.notify("At oldest quickfix list")
    end
    if next_index > #stack then
      return naive.notify("At newest quickfix list")
    end
    stack_index = next_index
    emit_changed()
    M.close()
    M.open()
  end

  local picker = picker_ui.open(rows, {
    preset = "ivy",
    header = header,
    prompt = prompt,
    action = "jump",
    search_detail = true,
    start_on_marked = true,
    placeholder = "Filter quickfix…",
    empty = "No matching quickfix items.",
    actions = {
      {
        key = "<C-x>",
        desc = "drop",
        run = function(row)
          M.remove(row.index)
          if #(current_list() and current_list().items or {}) > 0 then
            M.open()
          else
            naive.notify("Quickfix is empty")
          end
        end,
      },
    },
    keys = {
      n = {
        ["["] = function()
          switch(-1)
        end,
        ["]"] = function()
          switch(1)
        end,
      },
    },
    format_item = function(row)
      local label, detail = naive.locations.describe(row.item)
      local text = row.item.text or detail
      local pos = ("%d/%d"):format(row.index, #list.items)
      return label, text and (pos .. " · " .. text) or pos, row.index == list.index
    end,
    preview = function(row, size)
      local session = resolve_session(row.item)
      if session then
        return conversation.preview(session, size)
      end
      local label, detail = naive.locations.describe(row.item)
      local text = row.item.text or detail
      return text and (label .. "\n\n" .. text) or label
    end,
    preview_end = true,
    on_move = function(row)
      local session = resolve_session(row.item)
      naive.sessions.prefetch(session and session.id or nil)
    end,
    on_empty = function()
      naive.sessions.prefetch(nil)
    end,
  }, function(row)
    open_float = nil
    naive.sessions.prefetch(nil)
    if row then
      M.jump(row.index)
    end
  end)
  open_float = picker.float
end

if naive.role ~= "daemon" then
  picker_ui.actions.quickfix = function(picker)
    if not picker.opts.to_location then
      return
    end
    local items = picker:locations()
    if #items == 0 then
      return naive.notify("No items for quickfix")
    end
    local base = picker.opts.prompt or picker.opts.header or "Picker"
    local title = picker.query ~= "" and (base .. " · " .. picker.query) or base
    picker:close()
    M.set(items, { title = title })
    M.open()
  end
  picker_ui.keys.i["<C-q>"] = "quickfix"
  picker_ui.keys.n["<C-q>"] = "quickfix"
  local registered = false
  for _, hint in ipairs(picker_ui.action_hints) do
    if hint.action == "quickfix" then
      registered = true
      break
    end
  end
  if not registered then
    picker_ui.action_hints[#picker_ui.action_hints + 1] = {
      key = "<C-q>",
      action = "quickfix",
      desc = "quickfix",
      when = function(picker)
        return picker.opts.to_location ~= nil
          and #picker.matches > 0
          and not (picker.opts.actions and #picker.opts.actions > 0)
      end,
    }
  end
end

return M
