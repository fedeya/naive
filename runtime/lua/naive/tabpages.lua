-- Entries have stable identity even when a shell to their left exits.
-- Session zero is Home. A nil key displays the regular workspace.
local M = {}
local sessions = {}
local hidden = false

local function initial(key)
  local first = { key = key, name = "" }
  return { first, current = first, previous = first }
end

local function state(id)
  if not sessions[id] then sessions[id] = initial() end
  return sessions[id]
end

local function find(set, key)
  for i, item in ipairs(set) do
    if item.key == key then return item, i end
  end
end

local function select(set, item)
  if item and set.current ~= item then
    set.previous, set.current = set.current, item
  end
end

local function remove(set, index)
  local item = table.remove(set, index)
  if #set == 0 then set[1] = { name = "" } end
  if set.previous == item then set.previous = nil end
  if set.current == item then set.current = set.previous or set[1] end
  if not set.previous or set.previous == set.current then
    local home = find(set, nil)
    local _, current = find(set, set.current.key)
    set.previous = (home ~= set.current and home) or set[current - 1] or set[#set]
  end
end

function M.shell_only(id)
  return sessions[id] ~= nil and find(sessions[id], nil) == nil
end

naive.sessions.on_delete(function(id) sessions[id] = nil end)

naive.sessions.on_enter(function(session)
  local id = session.id
  if not sessions[id] and naive.g.default_tab == "shell"
    and not session.parent and not session.saved and session.turns == 0
    and not session.has_draft and not session.backend then
    return {}
  end
  state(id)
  return not M.shell_only(id)
end)

naive.windows.on_open(function(id, key, startup)
  if startup and not sessions[id] then
    sessions[id] = initial(key)
    return
  end
  local set = state(id)
  local item = find(set, key)
  if not item then
    item = { key = key, name = "" }
    set[#set + 1] = item
  end
  select(set, item)
end)

naive.windows.on_close(function(id, key)
  local set = sessions[id]
  if not set then return end
  local _, index = find(set, key)
  if index then remove(set, index) end
end)

naive.terminals.on_toggle(function(id)
  local set = state(id)
  select(set, find(set, nil) or set.previous)
end)

function M.key(id)
  local set = sessions[id]
  return set and set.current.key
end

---@param ctx Naive.Context
function naive.ui.compose(ctx)
  local key = M.key(ctx.active or 0)
  if not key then return naive.ui.root()(ctx) end
  local resource = ctx.windows[key]
  local window = naive.ui.windows { key = key, resource = resource, title = resource and naive.resources.title(resource) }
  if resource and resource.kind ~= "terminal" then return naive.ui.window_tab(ctx, window) end
  return naive.ui.terminal_tab(ctx, window)
end

-- Reading or cycling tabs during checkout must not pin a workspace tab.
local function current() return sessions[naive.windows.session()] or initial() end

function M.current()
  local set = current()
  local _, index = find(set, set.current.key)
  return index
end
function M.count() return #current() end
function M.is_terminal()
  local key = current().current.key
  if not key then return false end
  local resource = naive.windows.resource(key)
  return resource ~= nil and resource.kind == "terminal"
end

-- Selecting a hidden leaf also reveals its group in the bundled layout.
naive.windows.on_reveal(function(win)
  local set = current()
  local item = find(set, win.independent and win.group or nil)
  if item then naive.after_action(function() select(set, item) end) end
end)

function M.select(number)
  local set = current()
  local item = type(number) == "number" and set[number]
  if not item then return naive.notify("No such tab") end
  naive.after_action(function() select(set, item) end)
end

function M.last()
  local set = current()
  naive.after_action(function() select(set, set.previous) end)
end

function M.next() M.select(M.current() % M.count() + 1) end
function M.previous() M.select((M.current() - 2) % M.count() + 1) end

function M.agent()
  local id = naive.windows.session()
  if id == 0 then return naive.notify("Open a session first") end
  naive.sessions.edit()
  naive.after_action(function()
    local set = state(id)
    local home = find(set, nil)
    if not home then
      home = { name = "" }
      set[#set + 1] = home
    end
    select(set, home)
  end)
end

function M.close()
  local set, index = current(), M.current()
  local key = set.current.key
  if not key and (naive.windows.session() == 0 or #set == 1) then
    return naive.notify("The workspace tab stays open")
  end
  if key then
    naive.windows.release(key)
    if #set == 1 then naive.sessions.edit() end
  else
    naive.after_action(function() remove(set, index) end)
  end
end

function M.rename(name)
  local id = naive.windows.session()
  naive.after_action(function()
    state(id).current.name = name:gsub("%c", " "):match("^%s*(.-)%s*$")
  end)
end

function M.toggle_bar()
  naive.after_action(function() hidden = not hidden end)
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
    items[i] = { name = item.name, key = item.key, active = item == set.current }
  end
  return items
end

return M
