-- Restart data travels in argv. Only providers explicitly opting in with
-- save and restore may contribute a small, non-secret JSON value per view.
return function(provider_for, specs, views)
  local M, pending = {}, {}
  local prefix = "naive:views:1:"
  local queued

  function M.pack(data)
    local sessions, records = {}, {}
    for _, session in ipairs(naive.sessions.list()) do
      sessions[session.id] = session.uuid
      for _, item in ipairs(pending[session.uuid] or {}) do records[#records + 1] = item end
    end
    local ids = {}
    for id in pairs(views) do ids[#ids + 1] = id end
    table.sort(ids)
    for _, id in ipairs(ids) do
      local view = views[id]
      local entry = specs[view.resource]
      local provider, uuid = entry.provider, sessions[entry.session]
      if uuid and provider and provider == provider_for(entry.uri) and provider.save and provider.restore then
        local ok, state = pcall(provider.save, view.state)
        if ok and state ~= nil then
          records[#records + 1] = { session = uuid, uri = entry.uri, state = state }
        end
      end
    end
    if #records == 0 and (not data or data:sub(1, #prefix) ~= prefix) then return data end
    -- Keep opaque caller bytes intact, including an empty payload.
    local ok, json = pcall(naive.json.encode, records)
    if ok then
      local packed = prefix .. #json .. ":" .. json .. (data and "1" .. data or "0")
      if #packed <= 65536 then return packed end
    end
    naive.notify("Skipping plugin views · invalid or oversized restart data")
    return data
  end

  function M.unpack(data)
    if data:sub(1, #prefix) ~= prefix then return data end
    local size, start = data:match("^(%d+):()", #prefix + 1)
    if not size then return data end
    local tail = start + tonumber(size)
    local ok, records = pcall(naive.json.decode, data:sub(start, tail - 1))
    if not ok or type(records) ~= "table" then return data end
    for _, item in ipairs(records) do
      if type(item) == "table" and type(item.session) == "string" and type(item.uri) == "string" then
        local queue = pending[item.session] or {}
        queue[#queue + 1] = item
        pending[item.session] = queue
      end
    end
    if data:sub(tail, tail) == "1" then return data:sub(tail + 1) end
  end

  -- One placement per action, after the session has a measured layout.
  -- Never switch sessions or replay input, requests or terminal commands.
  function M.resume(session)
    local queue = pending[session.uuid]
    if not queue or queued then return end
    queued = true
    naive.defer(0, function()
      queued = nil
      if naive.windows.session() ~= session.id then return end
      local item = table.remove(queue, 1)
      if #queue == 0 then pending[session.uuid] = nil end
      local provider = provider_for(item.uri)
      if not provider or not provider.restore then return end
      local opts = provider.restore(item.uri, item.state)
      if opts then
        local resource = naive.resources.get_or_create { uri = item.uri }
        naive.windows.open(resource, opts)
      end
    end, true)
  end

  return M
end
