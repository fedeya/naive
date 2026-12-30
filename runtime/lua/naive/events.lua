local M = {}
local entries = setmetatable({}, { __mode = "k" })
local sequence = 0

function M.describe(owner, name, opts, group)
  if not name and not (opts and opts.desc) then
    return
  end
  sequence = sequence + 1
  entries[owner] = {
    name = name or "Listener",
    group = group,
    order = sequence,
    once = opts and opts.once,
    desc = opts and opts.desc,
  }
end

function M.remove(owner)
  entries[owner] = nil
end

function M._connect(source, fn, once)
  M.outside_render("listener registration")
  local entry = { callback = fn, once = once }
  local unsubscribe
  function entry.remove()
    if not entry.callback then
      return
    end
    entry.callback = nil
    M.remove(entry)
    if unsubscribe then
      return unsubscribe()
    end
    for i, item in ipairs(source.listeners) do
      if item == entry then
        table.remove(source.listeners, i)
        return
      end
    end
  end
  function entry.call(value)
    local callback = entry.callback
    if not callback then
      return
    end
    if entry.once then
      entry.remove()
    end
    callback(value)
  end
  if source.subscribe then
    unsubscribe = source.subscribe(entry.call)
  else
    table.insert(source.listeners, entry)
  end
  local function stop()
    M.outside_render("removing a listener")
    entry.remove()
  end
  return stop, entry
end

function M.subscribe(source, fn, opts, group)
  assert(type(fn) == "function", "expected a listener")
  opts = opts or {}
  assert(opts.once == nil or type(opts.once) == "boolean", "expected a boolean for once")
  assert(opts.desc == nil or type(opts.desc) == "string", "expected a listener description")
  local stop, entry = M._connect(source, fn, opts.once)
  M.describe(entry, source.name, opts, group)
  return stop
end

function M.local_events()
  local streams = {}
  return {
    on = function(name, callback, opts)
      streams[name] = streams[name] or naive.stream.new { deferred = true }
      return streams[name]:on(callback, opts)
    end,
    emit = function(name, event)
      if streams[name] then
        streams[name]:emit(event)
      end
    end,
  }
end

function M.show()
  local listeners = {}
  for _, entry in pairs(entries) do
    listeners[#listeners + 1] = entry
  end
  table.sort(listeners, function(a, b)
    return a.order < b.order
  end)
  naive.ui.select(listeners, {
    search_detail = true,
    header = "Event listeners",
    empty = "No listeners",
    action = "close",
    format_item = function(entry)
      local detail = entry.group or "Ungrouped"
      if entry.once then
        detail = detail .. " · once"
      end
      if entry.desc then
        detail = detail .. " · " .. entry.desc
      end
      return entry.name, detail
    end,
  }, function() end)
end

return M
