local next_id = 0
local request = naive.ui.loader(function(_, snapshot)
  if snapshot.started then return end
  snapshot.started = true
  snapshot.lookup(snapshot.key, function(items, hint)
    snapshot.items, snapshot.hint = items or {}, hint
    local waiting = snapshot.waiting
    snapshot.waiting = nil
    naive.defer(items and snapshot.ttl or 10000, snapshot.expire)
    for _, update in ipairs(waiting) do update() end
    naive.ui.redraw()
  end)
end)

return function(loading, ttl, lookup)
  local cache = {}
  return function(key, refresh)
    local snapshot = cache[key]
    if not snapshot then
      next_id = next_id + 1
      snapshot = {
        id = next_id, key = key, items = {}, hint = loading, waiting = {}, lookup = lookup, ttl = ttl,
        expire = function() cache[key] = nil end,
      }
      cache[key] = snapshot
    end
    if snapshot.waiting and refresh then table.insert(snapshot.waiting, refresh) end
    if not snapshot.started then request(snapshot.id, snapshot) end
    return snapshot.items, snapshot.hint, snapshot.waiting ~= nil
  end
end
