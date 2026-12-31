return function(provider_for, specs, views, enter_owner)
  local M, pending = {}, {}
  local prefix = "naive:views:1:"
  local queued

  local function save_view(resource, state)
    local entry = specs[resource]
    local provider = entry and entry.provider
    if not provider or provider ~= provider_for(entry.uri) or not provider.save or not provider.restore then return end
    local ok, saved = pcall(provider.save, state)
    if ok and saved ~= nil then return { uri = entry.uri, state = saved } end
  end

  local function encoder(groups, conversations, owners)
    return function(leaf)
      local win = groups[leaf.key]
      if win and win.resource ~= leaf.resource then win = nil end
      local state = win and win.state or leaf.initial
      local primary = win and win.primary or leaf.primary
      local token = leaf.saved
      if token then return token end
      local uuid = conversations[leaf.resource]
      if uuid then return { conversation = uuid } end
      local saved = state and save_view(leaf.resource, state)
      if not saved then return {} end
      local owner = specs[leaf.resource].session
      if owner then
        saved.session = owners[owner]
        if not saved.session then return {} end
      else
        saved.scope = "client"
      end
      if primary then saved.primary = primary.key end
      return saved
    end
  end

  local function decoder(session)
    local sessions = {}
    for _, s in ipairs(naive.sessions.list()) do sessions[s.uuid] = s end
    local function decode(item)
      if item.conversation then
        local target = sessions[item.conversation]
        return target and { resource = target.conversation }
      end
      if not item.uri then return end
      local provider = provider_for(item.uri)
      if not provider or not provider.restore then return end
      local owner = session
      if item.session ~= nil then
        owner = sessions[item.session]
        if not owner then return end
      end
      local guard <close> = enter_owner(owner)
      local opts = provider.restore(item.uri, item.state)
      if not opts then return end
      local resource = naive.resources.get_or_create { uri = item.uri, scope = item.scope }
      ---@cast resource Naive.WindowResource
      local primary = item.primary and naive.buffers.get_or_create(resource, item.primary)
      local function mount(id)
        local binding <close> = enter_owner(owner)
        naive.windows.set_resource(id, primary or resource, opts.state)
      end
      return { resource = resource, initial = opts.state, primary = primary, saved = item }, mount
    end
    return function(item)
      local ok, view, mount = pcall(decode, item)
      if ok then return view, mount end
    end
  end

  local function persistence()
    local owner = naive.role ~= "daemon" and naive.ui.layout_owner
    if owner and owner.save and owner.restore and type(owner.name) == "string" then return owner end
  end

  function M.pack(data)
    local records = {}
    local groups, conversations, owners = {}, {}, {}
    local owner = persistence()
    if owner then
      for _, view in pairs(views) do
        if view.group then groups[view.group] = view end
      end
      for _, win in ipairs(naive.windows.list()) do groups[win.group] = win end
    end
    local all = naive.sessions.list()
    for _, session in ipairs(all) do
      conversations[session.conversation] = session.uuid
      owners[session.id] = session.uuid
    end
    local encode = encoder(groups, conversations, owners)
    for _, session in ipairs(all) do
      if owner and not pending[session.uuid] then
        local ok, layout = pcall(owner.save, session, encode)
        if not ok or (layout ~= nil and type(layout) ~= "table") then
          naive.notify("Skipping invalid layout from " .. owner.name)
        elseif layout then
          records[#records + 1] = { session = session.uuid, provider = owner.name, layout = layout }
        end
      end
      for _, item in ipairs(pending[session.uuid] or {}) do records[#records + 1] = item end
    end
    if not owner then
      local ids = {}
      for id in pairs(views) do ids[#ids + 1] = id end
      table.sort(ids)
      for _, id in ipairs(ids) do
        local view = views[id]
        local uuid = owners[specs[view.resource].session]
        local saved = uuid and save_view(view.resource, view.state)
        if saved then
          saved.session = uuid
          records[#records + 1] = saved
        end
      end
    end
    if #records == 0 and (not data or data:sub(1, #prefix) ~= prefix) then return data end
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
      if type(item) == "table" and type(item.session) == "string" and (type(item.uri) == "string" or type(item.layout) == "table") then
        local queue = pending[item.session] or {}
        queue[#queue + 1] = item
        pending[item.session] = queue
      end
    end
    if data:sub(tail, tail) == "1" then return data:sub(tail + 1) end
  end

  function M.resume(session)
    local queue = pending[session.uuid]
    if not queue or queued then return end
    queued = true
    naive.defer(0, function()
      queued = nil
      if naive.windows.session() ~= session.id then return end
      local item = table.remove(queue, 1)
      if #queue == 0 then pending[session.uuid] = nil end
      if item.layout then
        local owner = persistence()
        if owner and owner.name == (item.provider or "naive.tabs") then
          local ok = pcall(owner.restore, session, item.layout, decoder(session))
          if not ok then naive.notify("Skipping invalid pane layout") end
        end
        return
      end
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
