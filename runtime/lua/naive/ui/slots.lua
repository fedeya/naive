-- A named place in a view that any plugin can fill and any layout can mount.
-- The layout decides what each entry receives and what to do with its result.

---@class Naive.SlotEntry
---@field name string
---@field fill function
---@field order number
---@field failed? boolean

---@class Naive.Slot
---@field name string
---@field private entries Naive.SlotEntry[]
local Slot = {}
Slot.__index = Slot

---@type table<string, Naive.Slot>
local slots = {}

---Add an entry, or replace the one with this name. Lower orders come first and
---names break ties, so a reload keeps the order.
---@param name string
---@param fill function
---@param opts? {order?: number} A replacement keeps the order of the entry it replaces. Otherwise 50.
---@return fun() remove
function Slot:add(name, fill, opts)
  assert(type(name) == "string" and name ~= "", "expected an entry name")
  assert(type(fill) == "function", "expected a function")
  local order = opts and opts.order
  for _, entry in ipairs(self.entries) do
    if entry.name == name then order = order or entry.order end
  end
  order = order or 50
  assert(type(order) == "number", "expected a numeric order")
  self:remove(name)
  local entry = { name = name, fill = fill, order = order }
  table.insert(self.entries, entry)
  table.sort(self.entries, function(a, b)
    if a.order ~= b.order then return a.order < b.order end
    return a.name < b.name
  end)
  return function()
    -- Leave a later entry with the same name alone.
    for i, other in ipairs(self.entries) do
      if other == entry then table.remove(self.entries, i) return end
    end
  end
end

---@param name string
---@return boolean removed
function Slot:remove(name)
  for i, entry in ipairs(self.entries) do
    if entry.name == name then
      table.remove(self.entries, i)
      return true
    end
  end
  return false
end

---The names of the entries, in the order they run.
---@return string[]
function Slot:names()
  local names = {}
  for i, entry in ipairs(self.entries) do names[i] = entry.name end
  return names
end

---Call the entries one at a time with the same arguments, in order. The loop
---gets the name of each entry and what it returned, and can change what the
---next entry sees in between. An entry that returns nil is left out. One that
---fails is left out too and reported once, so it cannot take the view with it.
---@param ... any
---@return fun(): string?, any
function Slot:each(...)
  local args = table.pack(...)
  -- An entry can add or remove others while it runs.
  local entries, index = { table.unpack(self.entries) }, 0
  return function()
    while true do
      index = index + 1
      local entry = entries[index]
      if not entry then return end
      local ok, value = pcall(entry.fill, table.unpack(args, 1, args.n))
      if ok then
        if value ~= nil then return entry.name, value end
      elseif not entry.failed then
        entry.failed = true
        local message = ("%s · %s: %s"):format(self.name, entry.name, tostring(value))
        naive.defer(0, function() naive.notify(message) end)
      end
    end
  end
end

---What every entry returned for these arguments, in order.
---@param ... any
---@return any[]
function Slot:collect(...)
  local results = {}
  for _, value in self:each(...) do results[#results + 1] = value end
  return results
end

---@param name string Such as `conversation.prompt` or `my-plugin.footer`.
---@return Naive.Slot
return function(name)
  assert(type(name) == "string" and name ~= "", "expected a slot name")
  local slot = slots[name]
  if not slot then
    slot = setmetatable({ name = name, entries = {} }, Slot)
    slots[name] = slot
  end
  return slot
end
