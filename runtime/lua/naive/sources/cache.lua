-- Share a deferred lookup between consumers of the same key.
return function(loading, ttl, lookup)
  local cache = {}
  return function(key, refresh)
    local snapshot = cache[key]
    if not snapshot then
      snapshot = { items = {}, hint = loading, waiting = {} }
      cache[key] = snapshot
      naive.defer(0, function()
        lookup(key, function(items, hint)
          snapshot.items, snapshot.hint = items or {}, hint
          local waiting = snapshot.waiting
          snapshot.waiting = nil
          naive.defer(items and ttl or 10000, function() cache[key] = nil end)
          for _, update in ipairs(waiting) do update() end
          naive.ui.redraw()
        end)
      end)
    end
    if snapshot.waiting and refresh then table.insert(snapshot.waiting, refresh) end
    return snapshot.items, snapshot.hint, snapshot.waiting ~= nil
  end
end
