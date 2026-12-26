local M = {}
local listeners = {}

---@class Naive.EventGroup
---@field name string
local Group = {}
Group.__index = Group

local function remove(list, index)
  local entry = table.remove(list, index)
  -- Queued actions hold the entry until their timer runs.
  entry.callback = nil
end

function Group:clear()
  for i = #listeners, 1, -1 do
    if listeners[i].group == self.name then remove(listeners, i) end
  end
end

---@param name string
---@param opts? {clear?: boolean}
---@return Naive.EventGroup
function M.group(name, opts)
  assert(type(name) == "string" and name ~= "", "expected a group name")
  local group = setmetatable({ name = name }, Group)
  if opts and opts.clear then group:clear() end
  return group
end

local function subscribe(list, group, name, callback, opts)
  assert(type(name) == "string" and name ~= "", "expected an event name")
  assert(type(callback) == "function", "expected an event callback")
  opts = opts or {}
  assert(opts.once == nil or type(opts.once) == "boolean", "expected a boolean for once")
  assert(opts.desc == nil or type(opts.desc) == "string", "expected a listener description")
  local entry = {
    group = group, name = name, callback = callback, once = opts.once, desc = opts.desc,
  }
  table.insert(list, entry)
  function entry.stop()
    for i, item in ipairs(list) do
      if item == entry then return remove(list, i) end
    end
  end
  return entry.stop
end

---@param name string
---@param callback function
---@param opts? Naive.ListenerOptions
---@return fun()
function M.on(name, callback, opts)
  return subscribe(listeners, nil, name, callback, opts)
end

---@param name string
---@param callback function
---@param opts? Naive.ListenerOptions
---@return fun()
---@overload fun(self: Naive.EventGroup, name: "session.create"|"session.enter", callback: fun(event: Naive.SessionEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "terminal.open_requested", callback: fun(event: Naive.TerminalOpenEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "terminal.bell", callback: fun(event: Naive.TerminalEvent), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "terminal.notification", callback: fun(event: Naive.TerminalNotification), opts?: Naive.ListenerOptions): fun()
---@overload fun(self: Naive.EventGroup, name: "selection.finish", callback: fun(event: Naive.SelectionEvent), opts?: Naive.ListenerOptions): fun()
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
  return subscribe(listeners, self.name, name, callback, opts)
end

---Each listener runs as a separate action so it can yield or fail independently.
---@param name string
---@param event? table
local function emit(list, name, event)
  assert(type(name) == "string" and name ~= "", "expected an event name")
  assert(event == nil or type(event) == "table", "expected an event table")
  event = event or {}
  for _, entry in ipairs(list) do
    if entry.name == name and not entry.queued then
      -- Reserve the first emission even if more arrive before the callback runs.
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
  emit(listeners, name, event)
end

-- A resource owns its listeners. The workspace event list must not pin it.
function M.local_events()
  local list = {}
  return {
    on = function(name, callback, opts) return subscribe(list, nil, name, callback, opts) end,
    emit = function(name, event) emit(list, name, event) end,
  }
end

---Run listeners in the caller's task, sharing changes and waiting across yields.
---@param name string
---@param event? table
---@return table
function M.dispatch(name, event)
  assert(type(name) == "string" and name ~= "", "expected an event name")
  assert(event == nil or type(event) == "table", "expected an event table")
  event = event or {}
  local snapshot = {}
  for _, entry in ipairs(listeners) do
    if entry.name == name then snapshot[#snapshot + 1] = entry end
  end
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
