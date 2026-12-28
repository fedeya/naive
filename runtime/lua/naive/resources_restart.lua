return function(provider_for, specs, views)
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

  local function save_tree(tree, groups, conversations)
    local layout = tree:save(function(leaf)
      local win = groups[leaf.key]
      local state = win and win.state or leaf.initial
      leaf.initial, leaf.primary = nil, nil
      local uuid = conversations[leaf.resource]
      if uuid then return { conversation = uuid } end
      return state and save_view(leaf.resource, state) or {}
    end)
    local function sizes(node)
      if node.kind == "split" then
        local size, sizing = naive.windows.split_size(node.key)
        if size then node.size, node.sizing = size, sizing end
      end
      for _, child in ipairs(node.children or {}) do sizes(child) end
    end
    sizes(layout.root)
    return layout
  end

  local function restore_tree(session, layout)
    local conversations = {}
    for _, s in ipairs(naive.sessions.list()) do conversations[s.uuid] = s.conversation end
    local function decode(node)
      local item = node.resource
      if item.conversation then return conversations[item.conversation] end
      if not item.uri then return end
      local provider = provider_for(item.uri)
      if not provider or not provider.restore then return end
      local opts = provider.restore(item.uri, item.state)
      if not opts then return end
      node.initial = opts.state
      return naive.resources.get_or_create { uri = item.uri }
    end
    local workspace = "workspace:" .. session.id
    local function remap(key)
      if key then return (key:gsub("^" .. layout.prefix, workspace)) end
    end
    local function prune(node)
      node.key, node.zoom, node.return_zoom = remap(node.key), remap(node.zoom), remap(node.return_zoom)
      if node.kind == "window" then
        local ok, resource = pcall(decode, node)
        if ok and resource then node.resource = resource return node end
        return
      end
      local children, active, history = {}, nil, nil
      for i, child in ipairs(node.children) do
        local kept = prune(child)
        if kept then
          table.insert(children, kept)
          if node.active == i then active = #children end
          if node.history == i then history = #children end
        end
      end
      if #children == 0 then return end
      if #children == 1 and node.kind ~= "tabs" then return children[1] end
      node.children, node.active, node.history = children, active or history or 1, history
      return node
    end
    layout.root, layout.zoomed = prune(layout.root), remap(layout.zoomed)
    if not layout.root then return end
    layout.prefix = workspace
    local tree = require("naive.panes").restore(layout, function(leaf) return leaf.resource end)
    if not tree:get(tree.zoomed) then tree.zoomed = nil end
    naive.tabs.restore(session.id, tree)
    local target = assert(tree.root)
    while target.children do target = target.children[target.active] end
    tree:focus(tree.zoomed or assert(target.key))
  end

  function M.pack(data)
    local sessions, records = {}, {}
    local groups, conversations = {}, {}
    local bundled = naive.role ~= "daemon" and naive.tabs.bundled()
    if bundled then
      for _, win in ipairs(naive.windows.list()) do groups[win.group] = win end
    end
    local all = naive.sessions.list()
    for _, session in ipairs(all) do conversations[session.conversation] = session.uuid end
    for _, session in ipairs(all) do
      local tree = bundled and naive.tabs.tree(session.id)
      if tree and tree.root then
        local tabs = assert(tree.root.children)
        if not pending[session.uuid] and (#tabs > 1 or tabs[1].kind ~= "window"
            or tabs[1].label or tabs[1].resource ~= session.conversation) then
          records[#records + 1] = { session = session.uuid, layout = save_tree(tree, groups, conversations) }
        end
      else
        sessions[session.id] = session.uuid
      end
      for _, item in ipairs(pending[session.uuid] or {}) do records[#records + 1] = item end
    end
    local ids = {}
    for id in pairs(views) do ids[#ids + 1] = id end
    table.sort(ids)
    for _, id in ipairs(ids) do
      local view = views[id]
      local uuid = sessions[specs[view.resource].session]
      local saved = uuid and save_view(view.resource, view.state)
      if saved then
        saved.session = uuid
        records[#records + 1] = saved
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
        if naive.tabs.bundled() then
          local ok = pcall(restore_tree, session, item.layout)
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
