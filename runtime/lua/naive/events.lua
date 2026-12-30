local M = {}
local listeners = {}
local by_name = {}
local scopes = {}

function M._own(group, scope)
  scopes[scope] = group
  scope:defer(function() scopes[scope] = nil end)
end

---@class Naive.EventGroup
---@field name string
---@field role? "daemon"|"client" The side that its listeners run on. Both without it.
---@field muted boolean Whether its listeners belong to the other role.
local Group = {}
Group.__index = Group

local function remove_from(list, entry)
  for i, item in ipairs(list) do
    if item == entry then
      table.remove(list, i)
      return
    end
  end
end

local function remove(list, index, index_map)
  local entry = table.remove(list, index)
  if index_map then
    local bucket = index_map[entry.name]
    if bucket then
      remove_from(bucket, entry)
      if #bucket == 0 then index_map[entry.name] = nil end
    end
  end
  entry.callback = nil
end

---Remove the listeners of the group. With a role, leave those that the group
---registered for the other side or for both.
function Group:clear()
  M.outside_render("clearing listeners")
  local closing = {}
  for scope, group in pairs(scopes) do
    if group.name == self.name and (not self.role or group.role == self.role) then
      closing[#closing + 1] = scope
    end
  end
  for i = #listeners, 1, -1 do
    local entry = listeners[i]
    if entry.group == self.name and (not self.role or entry.role == self.role) then remove(listeners, i, by_name) end
  end
  for _, scope in ipairs(closing) do scope:close() end
end

---@param name string
---@param opts? {clear?: boolean, role?: "daemon"|"client"} With a role, its listeners only run on that side of the workspace.
---@return Naive.EventGroup
function M.group(name, opts)
  assert(type(name) == "string" and name ~= "", "expected a group name")
  local role = opts and opts.role
  assert(role == nil or role == "daemon" or role == "client", "expected daemon or client as the role of a group")
  local muted = role ~= nil and naive.role ~= "combined" and role ~= naive.role
  local group = setmetatable({ name = name, role = role, muted = muted }, Group)
  if opts and opts.clear then group:clear() end
  return group
end

---@param group? Naive.EventGroup
local function subscribe(list, index_map, group, name, callback, opts)
  assert(type(name) == "string" and name ~= "", "expected an event name")
  M.outside_render("listener registration")
  assert(type(callback) == "function", "expected an event callback")
  opts = opts or {}
  assert(opts.once == nil or type(opts.once) == "boolean", "expected a boolean for once")
  assert(opts.desc == nil or type(opts.desc) == "string", "expected a listener description")
  local entry = {
    group = group and group.name, role = group and group.role,
    name = name, callback = callback, once = opts.once, desc = opts.desc,
  }
  table.insert(list, entry)
  if index_map then
    local bucket = index_map[name]
    if not bucket then
      bucket = {}
      index_map[name] = bucket
    end
    bucket[#bucket + 1] = entry
  end
  function entry.stop()
    M.outside_render("removing a listener")
    for i, item in ipairs(list) do
      if item == entry then return remove(list, i, index_map) end
    end
  end
  return entry.stop
end

---Listen on both sides of the workspace. Use a group with a role for one of them.
---@param name string
---@param callback function
---@param opts? Naive.ListenerOptions
---@return fun()
function M.on(name, callback, opts)
  return subscribe(listeners, by_name, nil, name, callback, opts)
end

---@param name string
---@param callback function
---@param opts? Naive.ListenerOptions
---@return fun()
---@overload fun(self: Naive.EventGroup, name: "storage.ready", callback: fun(), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "session.create"|"session.enter"|"session.synced", callback: fun(event: Naive.SessionEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "terminal.open_requested", callback: fun(event: Naive.TerminalOpenEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "terminal.bell", callback: fun(event: Naive.TerminalEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "terminal.notification", callback: fun(event: Naive.TerminalNotification), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "selection.finish", callback: fun(event: Naive.SelectionEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "yank", callback: fun(event: Naive.YankEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "put", callback: fun(event: Naive.PutEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "jump", callback: fun(event: Naive.JumpEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "session.request", callback: fun(event: Naive.RequestEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "session.background", callback: fun(event: Naive.SessionEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "session.idle", callback: fun(event: Naive.IdleEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "workspace.focus", callback: fun(event: {attached: boolean, focused: boolean}), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "session.finish", callback: fun(event: Naive.FinishEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "session.directory", callback: fun(event: Naive.DirectoryEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "session.signal", callback: fun(event: Naive.SignalEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "session.moved", callback: fun(event: Naive.MoveEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "github.merged", callback: fun(event: Naive.MergeEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "session.before_prepare", callback: fun(event: Naive.PrepareEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "session.before_submit", callback: fun(event: Naive.SubmitEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "session.before_backend_change", callback: fun(event: Naive.BackendChange), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "backend.options", callback: fun(event: {backend: string}), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "session.backend_changed", callback: fun(event: Naive.BackendEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "session.agent_label", callback: fun(event: Naive.AgentLabel), opts?: Naive.ListenerOptions): fun()
function Group:on(name, callback, opts)
  if self.muted then return function() end end
  return subscribe(listeners, by_name, self, name, callback, opts)
end

---Each listener runs as a separate action so it can yield or fail independently.
---@param name string
---@param event? table
local function emit(list, name, event)
  assert(type(name) == "string" and name ~= "", "expected an event name")
  assert(event == nil or type(event) == "table", "expected an event table")
  if not list then return end
  M.outside_render("event delivery")
  event = event or {}
  for _, entry in ipairs(list) do
    if entry.name == name and not entry.queued then
      if entry.once then entry.queued = true end
      naive.defer(0, function()
        local callback = entry.callback
        if not callback then return end
        if entry.once then entry.stop() end
        callback(event)
      end, true)
    end
  end
end

function M.emit(name, event)
  emit(by_name[name], name, event)
end

function M.local_events()
  local list, indexed = {}, {}
  return {
    on = function(name, callback, opts) return subscribe(list, indexed, nil, name, callback, opts) end,
    emit = function(name, event) emit(indexed[name], name, event) end,
  }
end

---@param name string
---@return boolean
function M.listening(name) return by_name[name] ~= nil end

---Run listeners in the caller's task, sharing changes and waiting across yields.
---@param name string
---@param event? table
---@return table
function M.dispatch(name, event)
  assert(type(name) == "string" and name ~= "", "expected an event name")
  assert(event == nil or type(event) == "table", "expected an event table")
  event = event or {}
  local bucket = by_name[name]
  if not bucket then return event end
  local snapshot = { table.unpack(bucket) }
  for _, entry in ipairs(snapshot) do
    if event.cancelled then break end
    local callback = entry.callback
    if callback and not entry.queued then
      if entry.once then entry.stop() end
      callback(event)
    end
  end
  return event
end

function M.show()
  naive.ui.select({ table.unpack(listeners) }, {
    search_detail = true,
    header = "Event listeners", empty = "No listeners", action = "close",
    format_item = function(entry)
      local detail = entry.group or "Ungrouped"
      if entry.once then detail = detail .. " · once" end
      if entry.desc then detail = detail .. " · " .. entry.desc end
      return entry.name, detail
    end,
  }, function() end)
end

return M
