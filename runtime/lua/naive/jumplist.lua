local locations = naive.locations or require("naive.locations")

local M = {}

M.max = 100

---@type Naive.Location[]
local entries = {}
local index = 1
local active
local suppress

local function prune()
  local kept, next_index = {}, 1
  for i, loc in ipairs(entries) do
    if locations.valid(loc) then
      kept[#kept + 1] = loc
      if i < index then
        next_index = #kept + 1
      end
      if i == index then
        next_index = #kept
      end
    end
  end
  if index > #entries then
    next_index = #kept + 1
  end
  entries, index = kept, math.min(next_index, #kept + 1)
end

---@param loc Naive.Location
local function append(loc)
  if #entries > 0 and locations.same(entries[#entries], loc) then
    entries[#entries] = loc
    return
  end
  entries[#entries + 1] = loc
  if #entries > M.max then
    table.remove(entries, 1)
  end
end

---Whether the jumplist is currently restoring a saved location.
---@return boolean
function M.navigating()
  return locations.navigating()
end

---Record a jump origin before moving elsewhere. Defaults to the current location.
---@param loc? Naive.Location
---@return boolean
function M.push(loc)
  if locations.navigating() then
    return false
  end
  loc = loc or locations.current()
  if not loc then
    return false
  end
  if index <= #entries then
    for i = #entries, index + 1, -1 do
      entries[i] = nil
    end
  end
  append(loc)
  index = #entries + 1
  return true
end

---@param loc Naive.Location
---@return boolean
local function travel(loc)
  local current = naive.sessions.list({ active = true })[1]
  local target_session = loc.uuid and naive.sessions.list({ uuid = loc.uuid })[1]
    or (loc.session and naive.sessions.list({ id = loc.session })[1])
  if target_session and (not current or current.id ~= target_session.id) then
    suppress = target_session.id
    naive.defer(0, function()
      if suppress == target_session.id then
        suppress = nil
      end
    end)
  end
  local jumped = locations.jump(loc)
  if jumped and target_session then
    active = { session = target_session.id, uuid = target_session.uuid }
  end
  return jumped == true
end

---Jump backward in the jump list.
---@param count? integer|Naive.DocumentAction
---@return boolean
function M.back(count)
  local steps = math.max(1, type(count) == "number" and count or (type(count) == "table" and count.count) or 1)
  prune()
  if #entries == 0 then
    naive.notify("No older jump")
    return false
  end
  local here = locations.current()
  local at_tip = index > #entries
  if at_tip and here then
    append(here)
    index = #entries
  end
  local target = index
  local remaining = steps
  while remaining > 0 and target > 1 do
    target = target - 1
    if not (here and target == index - 1 and locations.same(entries[target], here)) then
      remaining = remaining - 1
    end
  end
  if target == index or (at_tip and here and locations.same(entries[target], here)) then
    naive.notify("No older jump")
    return false
  end
  index = target
  return travel(entries[index])
end

---Jump forward in the jump list.
---@param count? integer|Naive.DocumentAction
---@return boolean
function M.forward(count)
  local steps = math.max(1, type(count) == "number" and count or (type(count) == "table" and count.count) or 1)
  prune()
  if index >= #entries then
    naive.notify("No newer jump")
    return false
  end
  local target = math.min(#entries, index + steps)
  if target == index then
    naive.notify("No newer jump")
    return false
  end
  index = target
  return travel(entries[index])
end

---Jump directly to an entry by its 1-based index in `list()`.
---@param target integer
---@return boolean
function M.goto_index(target)
  prune()
  if type(target) ~= "number" or target < 1 or target > #entries then
    return false
  end
  index = target
  return travel(entries[index])
end

---Valid entries from oldest to newest and the current 1-based position.
---@return Naive.Location[] entries
---@return integer current
function M.list()
  prune()
  local copy = {}
  for i, loc in ipairs(entries) do
    copy[i] = loc
  end
  return copy, index
end

---Remove every recorded jump.
function M.clear()
  entries = {}
  index = 1
end

---@param delta integer
---@return string
local function offset_label(delta)
  if delta == 0 then
    return "current"
  end
  if delta < 0 then
    return ("−%d"):format(-delta)
  end
  return ("+%d"):format(delta)
end

---Open a picker over the jump list.
function M.pick()
  prune()
  local here = locations.current()
  local items = {}
  local pivot = index
  local tip = index > #entries
  if tip and here and (#entries == 0 or not locations.same(entries[#entries], here)) then
    pivot = #entries + 1
    items[#items + 1] = { loc = here, index = pivot, current = true, offset = 0 }
  elseif tip and #entries > 0 then
    pivot = #entries
  end
  for i = #entries, 1, -1 do
    items[#items + 1] = {
      loc = entries[i],
      index = i,
      current = i == pivot,
      offset = i - pivot,
    }
  end
  if #items <= 1 and #entries == 0 then
    return naive.notify("No jumps yet")
  end

  naive.ui.select(items, {
    preset = "dropdown",
    prompt = "Jumps",
    action = "jump",
    search_detail = true,
    start_on_marked = true,
    placeholder = "Filter jumps…",
    empty = "No matching jumps.",
    format_item = function(item)
      local label, detail = locations.describe(item.loc)
      local pos = offset_label(item.offset)
      return label, detail and (pos .. " · " .. detail) or pos, item.current
    end,
    to_location = function(item)
      return item.loc
    end,
  }, function(item)
    if not item or item.current then
      return
    end
    local target = item.index
    if tip and here then
      local before = #entries
      append(here)
      if before == M.max and #entries == M.max and entries[#entries] == here then
        target = target - 1
      end
    end
    M.goto_index(math.max(1, target))
  end)
end

if naive.role ~= "daemon" then
  local ok, current = pcall(function()
    return naive.sessions.list({ active = true })[1]
  end)
  if ok and current then
    active = { session = current.id, uuid = current.uuid }
  end
  local group = naive.scope("jumplist", { clear = true, role = "client" })
  group:hook(naive.locations.jump, function(event)
    if event.location then
      M.push(event.location)
    end
  end, { desc = "Record jump origins" })
  group:watch(naive.workspace.active_session, function(id)
    local entered = id and naive.sessions.list({ id = id })[1]
    if not entered then return end
    if suppress == entered.id then
      suppress = nil
      active = { session = entered.id, uuid = entered.uuid }
      return
    end
    suppress = nil
    local previous
    if active and active.session ~= entered.id then
      previous = naive.sessions.list({ id = active.session })[1]
    elseif not active then
      for _, session in ipairs(naive.sessions.list()) do
        if
          session.id ~= entered.id
          and session.visited > 0
          and (not previous or session.visited > previous.visited)
        then
          previous = session
        end
      end
    end
    if previous then
      local leaving = locations.current { session = previous }
      if leaving then
        M.push(leaving)
      end
    end
    active = { session = entered.id, uuid = entered.uuid }
  end, { desc = "Record session jumps" })
end

return M
