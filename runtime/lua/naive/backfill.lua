local group = naive.scope("backfill", { clear = true, role = "daemon" })
local failures, queue, next_page = {}, {}, 1

local function priority(a, b)
  if (a.provider == "claude") ~= (b.provider == "claude") then
    return a.provider == "claude"
  end
  if a.updated_at ~= b.updated_at then
    return a.updated_at > b.updated_at
  end
  return a.id < b.id
end

local function tick()
  if next_page > #queue then
    return naive.sessions.incomplete(function(rows)
      if group.closed then return end
      queue, next_page = {}, 1
      for _, row in ipairs(rows or {}) do
        local failed = failures[row.id]
        if not row.offline and (not failed or failed.retry <= os.time()) then
          queue[#queue + 1] = row
        end
      end
      if #queue == 0 then
        return naive.defer(15000, tick)
      end
      table.sort(queue, priority)
      tick()
    end)
  end

  local id = queue[next_page].id
  next_page = next_page + 1
  local session = naive.sessions.list({ id = id })[1]
  if not session or session.busy then
    return naive.defer(2000, tick)
  end
  naive.sessions.backfill(id, function(saved, reason)
    if group.closed then return end
    if reason then
      local last = failures[id]
      local delay = math.min(3600, last and last.delay * 2 or 60)
      failures[id] = { delay = delay, retry = os.time() + delay }
    elseif saved then
      failures[id] = nil
    end
    naive.defer(2000, tick)
  end)
end

group:defer(function() naive.cancel_timer(tick) end)
group:watch(naive.workspace.storage_ready, function(ready)
  if ready then naive.defer(2000, tick) end
end, { immediate = true, name = "workspace.storage_ready", desc = "Archive earlier conversation pages" })

return group
