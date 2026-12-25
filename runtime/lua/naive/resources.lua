-- Rust owns the split trees. Lua pins mounted handles, including hidden
-- windows, and owns the model and the private state of each view.
return function(lent, request)
  local M, ui, windows = {}, naive.ui, naive.windows
  local events = require("naive.events")
  local specs = setmetatable({}, { __mode = "k" })
  local named = setmetatable({}, { __mode = "v" })
  local mounted, views, providers = {}, {}, {}

  local function handle(resource)
    return mounted[resource.plugin] or resource
  end

  function M.create(spec)
    assert(type(spec.render) == "function", "expected render(win)")
    local resource = lent.new_resource()
    specs[resource] = { spec = spec, events = events.local_events(), states = {} }
    if spec.setup then spec.setup(resource) end
    return resource
  end

  function M.register(scheme, provider)
    assert(scheme:match("^[%a][%w+.-]*$") and type(provider.open) == "function", "expected a scheme and open(uri)")
    assert(not providers[scheme], "resource scheme already registered")
    providers[scheme] = provider
    return function()
      if providers[scheme] == provider then providers[scheme] = nil end
    end
  end

  local function provider_for(uri)
    return providers[uri:match("^([%a][%w+.-]*):")]
  end

  function M.get_or_create(opts)
    local uri, scope = opts.uri, opts.scope or "session"
    assert(type(uri) == "string" and uri ~= "", "expected a resource URI")
    assert(scope == "session" or scope == "client", "expected session or client scope")
    local session = scope == "session" and windows.session() or nil
    local key = (session or "client") .. ":" .. uri
    if named[key] then return named[key] end
    local provider = not opts.render and assert(provider_for(uri), "unknown resource scheme")
    local spec = provider and assert(provider.open(uri), "provider did not return a resource spec") or opts
    local resource = M.create(spec)
    local entry = specs[resource]
    entry.uri, entry.session, entry.key, entry.provider = uri, session, key, provider
    named[key] = resource
    return resource
  end

  function M.on(resource, name, callback, opts)
    assert(name == "visible" or name == "hidden" or name == "dispose", "unknown resource event")
    return assert(specs[handle(resource)], "expected a plugin resource").events.on(name, callback, opts)
  end

  function M.title(resource)
    if resource.kind == "conversation" then return "Agent" end
    local entry = specs[handle(resource)]
    return entry and (entry.spec.title or "Plugin")
  end

  function M.states(resource)
    local states = {}
    for id, state in pairs(assert(specs[handle(resource)], "expected a plugin resource").states) do
      states[id] = state
    end
    return states
  end

  function M.visible(resource)
    local entry = specs[handle(resource)]
    return entry ~= nil and entry.visible == true
  end

  local function snapshot(win)
    local view = views[win.id]
    if view then
      win.resource, win.state = view.resource, view.state
      win.uri = specs[view.resource].uri
    end
    return win
  end

  function windows.current()
    local win = lent.windows and lent.windows(true)[1]
    if win then return snapshot(win) end
  end

  function windows.list()
    local items = assert(lent.windows, "call from an action callback")(false)
    for _, win in ipairs(items) do snapshot(win) end
    return items
  end

  function windows.get(id)
    for _, win in ipairs(windows.list()) do
      if win.id == id then return win end
    end
  end

  function windows.find(filter)
    local best
    for _, win in ipairs(windows.list()) do
      if (not filter.resource or filter.resource == win.resource)
          and (not filter.uri or filter.uri == win.uri)
          and (filter.visible == nil or filter.visible == win.visible) then
        if win.focused then return win end
        if not best or (win.visible and not best.visible) then best = win end
      end
    end
    return best
  end

  local reveal
  function windows.on_reveal(handler)
    assert(type(handler) == "function", "expected a callback")
    local previous = reveal
    reveal = handler
    return previous
  end

  function windows.focus(id)
    local win = assert(windows.get(id), "window closed")
    request { action = "focus_window", id = id }
    if not win.visible and reveal then reveal(win) end
  end

  function windows.close(id)
    if id == nil then return request { action = "close" } end
    request { action = "close_window", id = id }
  end

  local function attach(id, resource, state)
    mounted[resource.plugin] = resource
    views[id] = { resource = resource, state = state }
    specs[resource].states[id] = state
  end

  function windows.open(resource, opts)
    opts = opts or {}
    resource = handle(resource)
    assert(not (opts.tab and (opts.split or opts.replace)), "choose a tab, a split or a replacement")
    assert(not opts.split or opts.split == "right" or opts.split == "down", "expected right or down")
    assert(not opts.state or type(opts.state) == "table", "expected initial window state")
    local entry = specs[resource]
    if resource.plugin then
      assert(entry and not entry.disposed, "invalid plugin resource")
      assert(not entry.session or entry.session == windows.session(), "resource belongs to another session")
    end
    if opts.reuse then
      local win = windows.find { resource = resource }
      if win then return windows.focus(win.id) end
    end
    request {
      action = "open_resource", resource = resource, tab = opts.tab, right = opts.split ~= "down",
      collapse_below = opts.collapse_below or 0, replace = opts.replace,
      mounted = entry and function(id) attach(id, resource, opts.state or {}) end,
    }
  end

  function windows.visible(id)
    if views[id] then return views[id].visible == true end
    local win = lent.windows and windows.get(id)
    return win ~= nil and win.visible
  end

  local restart = require("naive.resources_restart")(provider_for, specs, views)
  M._pack, M._unpack = restart.pack, restart.unpack

  -- A render may visit the same resource in several splits. Publish a
  -- transition only after all of them have been composed.
  function ui._sync_windows(live)
    for id, token in pairs(live) do
      if not views[id] then attach(id, mounted[token], {}) end
    end
    for id, view in pairs(views) do
      view.visible = false
      local entry = specs[view.resource]
      entry.next_visible = false
      if not live[id] then
        views[id], entry.states[id] = nil, nil
        local close = entry.spec.on_close
        if close then naive.defer(0, function() close(id, view.state) end, true) end
      end
    end
  end

  function ui._finish_windows(session)
    for token, resource in pairs(mounted) do
      local entry = specs[resource]
      if entry.next_visible ~= (entry.visible or false) then
        entry.visible = entry.next_visible
        entry.events.emit(entry.visible and "visible" or "hidden", { resource = resource })
      end
      if not next(entry.states) then
        mounted[token] = nil
        if entry.key then
          named[entry.key], entry.disposed = nil, true
        end
        entry.events.emit("dispose", { resource = resource })
      end
    end
    if session then restart.resume(session) end
  end

  local function key(win, name)
    return "@window:" .. win.id .. ":" .. name
  end

  function M._render(win)
    local view = views[win.id]
    local entry = specs[view.resource]
    view.visible, entry.next_visible = true, true
    win.resource, win.state, win.key = view.resource, view.state, key
    return entry.spec.render(win)
  end

  return M
end
