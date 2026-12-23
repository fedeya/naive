-- Entries have stable identity even when a shell to their left exits.
-- Session zero is Home. A nil group displays the regular workspace.
local M = {}
local sessions = {}
local hidden = false

local function state(id)
  local set = sessions[id]
  if not set then
    local home = { name = "" }
    set = { home, current = home, previous = home }
    sessions[id] = set
  end
  return set
end

local function find(set, group)
  for i, item in ipairs(set) do
    if item.group == group then return item, i end
  end
end

local function select(set, item)
  if item and set.current ~= item then
    set.previous, set.current = set.current, item
  end
  return { group = set.current.group }
end

local function remove(set, index)
  local item = table.remove(set, index)
  local empty = #set == 0
  if empty then set[1] = { name = "" } end
  if set.previous == item then set.previous = nil end
  if set.current == item then set.current = set.previous or set[1] end
  if not set.previous or set.previous == set.current then
    local home = find(set, nil)
    local _, current = find(set, set.current.group)
    set.previous = (home ~= set.current and home) or set[current - 1] or set[#set]
  end
  return { group = set.current.group, edit = empty }
end

function M.shell_only(id)
  return sessions[id] ~= nil and find(sessions[id], nil) == nil
end

naive.windows.on_group(function(event)
  local id, kind = event.session, event.kind
  if kind == "forget" then sessions[id] = nil; return end
  if kind == "enter" and not sessions[id] and naive.g.default_tab == "shell"
    and not event.parent and not event.saved and event.turns == 0
    and not event.has_draft and not event.backend then
    return { terminal = {} }
  end
  if kind == "created" and id ~= 0 and not sessions[id] and naive.g.default_tab == "shell" then
    local first = { group = event.group, name = "" }
    sessions[id] = { first, current = first, previous = first }
  end
  local set = state(id)
  if kind == "enter" then
    return { group = set.current.group, connect = not M.shell_only(id) }
  elseif kind == "toggle" then
    return select(set, find(set, nil) or set.previous)
  end
  local item, index = find(set, event.group)
  if kind == "removed" then
    if index then return remove(set, index) end
  elseif kind == "created" and not item then
    item = { group = event.group, name = "" }
    set[#set + 1] = item
  end
  return select(set, item)
end)

local function current() return state(naive.windows.session()) end

function M.current()
  local set = current()
  local _, index = find(set, set.current.group)
  return index
end
function M.count() return #current() end
function M.is_terminal() return current().current.group ~= nil end

function M.select(number)
  local set = current()
  local item = type(number) == "number" and set[number]
  if not item then return naive.notify("No such tab") end
  naive.windows.change_group(function() return select(set, item) end)
end

function M.last()
  local set = current()
  naive.windows.change_group(function() return select(set, set.previous) end)
end

function M.next() M.select(M.current() % M.count() + 1) end
function M.previous() M.select((M.current() - 2) % M.count() + 1) end

function M.agent()
  if naive.windows.session() == 0 then return naive.notify("Open a session first") end
  naive.windows.change_group(function(id)
    local set = state(id)
    local home = find(set, nil)
    if not home then
      home = { name = "" }
      set[#set + 1] = home
    end
    select(set, home)
    return { edit = true }
  end)
end

function M.close()
  local set, index = current(), M.current()
  local group = set.current.group
  if not group and (naive.windows.session() == 0 or #set == 1) then
    return naive.notify("The workspace tab stays open")
  end
  naive.windows.change_group(function()
    local plan = remove(set, index)
    plan.release = group
    return plan
  end)
end

function M.rename(name)
  naive.windows.change_group(function(id)
    state(id).current.name = name:gsub("%c", " "):match("^%s*(.-)%s*$")
  end)
end

function M.toggle_bar()
  naive.windows.change_group(function() hidden = not hidden end)
end

function M.visible(id)
  local set = sessions[id]
  return not hidden and set ~= nil and #set > 1
end

function M.list(id)
  local set = sessions[id]
  if not set then return { { name = "", active = true } } end
  local items = {}
  for i, item in ipairs(set) do
    items[i] = { name = item.name, group = item.group, active = item == set.current }
  end
  return items
end

return M
