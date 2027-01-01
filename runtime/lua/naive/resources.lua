return function(lent, request, layout)
  local workspace
  local M, ui, windows = {}, naive.ui, naive.windows
  local events = require("naive.events")
  local specs = setmetatable({}, { __mode = "k" })
  local named = setmetatable({}, { __mode = "v" })
  local anonymous = setmetatable({}, { __mode = "v" })
  local mounted, views, providers = {}, {}, {}

  local function bind(resource, spec, provider, session, key)
    local entry = {
      spec = spec, provider = provider, uri = resource.uri, session = session, key = key,
      events = events.local_events(), states = {}, visible = false,
    }
    specs[resource] = entry
    if spec.setup then spec.setup(resource) end
    return entry
  end

  local function entry_for(resource)
    local entry = specs[resource]
    if entry then return entry end
    local provider = assert(providers[resource.kind], "unknown resource")
    entry = bind(resource, provider, provider)
    mounted[resource] = entry
    return entry
  end

  local documents = require("naive.buffers")(lent, entry_for)
  naive.buffers = documents.api

  function M.create(spec)
    assert(type(spec.render) == "function", "expected render(win)")
    local resource = lent.new_resource()
    anonymous[resource.uri] = resource
    bind(resource, spec)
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

  local function enter_owner(owner)
    if owner.id == lent.session then return end
    local session, conversation = lent.session, lent.conversation
    lent.session, lent.conversation = owner.id, owner.conversation
    return setmetatable({}, { __close = function()
      lent.session, lent.conversation = session, conversation
    end })
  end

  function M.get_or_create(opts)
    local uri, scope = opts.uri, opts.scope or "session"
    assert(type(uri) == "string" and uri:match("^[%a][%w+.-]*:.+"), "expected a resource URI")
    assert(scope == "session" or scope == "client", "expected session or client scope")
    assert(opts.session == nil or scope == "session", "session requires session scope")
    local owner
    if opts.session ~= nil then
      owner = assert(naive.sessions.list({ id = opts.session })[1], "unknown session")
    end
    local session = scope == "session" and (owner and owner.id or windows.session()) or nil
    local key = (session or "client") .. ":" .. uri
    if named[key] then return named[key] end
    local guard <close> = owner and enter_owner(owner) or nil
    local provider = provider_for(uri)
    assert(not (opts.render and provider), "registered scheme owns this URI")
    local spec = opts
    if not opts.render then
      assert(provider, "unknown resource scheme")
      spec = assert(provider.open(uri), "resource unavailable")
      if type(spec) == "userdata" then
        assert(spec.uri == uri, "provider returned a different resource")
        return spec
      end
    end
    assert(type(spec.render) == "function", "expected render(win)")
    local resource = lent.new_resource(uri, session and lent.conversation)
    bind(resource, spec, provider, session, key)
    named[key] = resource
    return resource
  end

  function M.on(resource, name, callback, opts)
    assert(name == "visible" or name == "hidden" or name == "dispose", "unknown resource event")
    return entry_for(resource).events.on(name, callback, opts)
  end

  function M.title(resource)
    local title = entry_for(resource).spec.title
    if type(title) == "function" then return title(resource) end
    return title or "Plugin"
  end

  function M.states(resource)
    local states = {}
    for id, state in pairs(entry_for(resource).states) do states[id] = state end
    return states
  end

  function M.visible(resource)
    return entry_for(resource).visible
  end

  function M.visibility(resource)
    local entry = entry_for(resource)
    entry.visibility = entry.visibility or naive.state.atom(entry.visible)
    return entry.visibility
  end

  function M.scope(resource)
    local entry = entry_for(resource)
    assert(not entry.disposed, "resource disposed")
    entry.scope = entry.scope or naive.scope()
    return entry.scope
  end

  function windows.reading(win, height)
    local view = views[win.id]
    if view and view.resource == win.resource and view.state.reading then
      view.state.reading(win, height)
    end
  end

  local function decorate(win)
    local owner = ui.layout_owner
    if owner and owner.decorate then owner.decorate(win) end
  end
  local tracked = setmetatable({}, { __mode = "v" })
  local function snapshot(win)
    decorate(win)
    local view = views[win.id]
    win.uri = win.resource.uri
    win.state = view and view.state
    win.width, win.height = view and view.width, view and view.height
    win.floating = win.visible and win.floating or false
    win.primary = view and view.primary
    windows.reading(win)
    return win
  end

  function windows.in_layout_split()
    return lent.layout_split and lent.layout_split() or false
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
      if (not filter.group or filter.group == win.group) and (not filter.resource or filter.resource == win.resource)
          and (not filter.primary or filter.primary == win.primary)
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
    local handler = reveal or (ui.layout_owner and ui.layout_owner.reveal)
    if not win.visible and handler then handler(win) end
  end

  function windows.close(id)
    layout(function()
      local owner = ui.layout_owner
      local win = id and windows.get(id) or nil
      if not id then win = windows.current() end
      if not (win and owner and owner.close and owner.close(win)) then naive.notify("Only one window") end
    end)
  end

  local function detach(id, view)
    local entry = specs[view.resource]
    views[id], entry.states[id] = nil, nil
    local close = entry.spec.on_close
    if close then naive.defer(0, function() close(id, view.state) end) end
  end

  local function attach(id, resource, state)
    local view = views[id]
    if view and view.resource == resource then return view end
    if view then detach(id, view) end
    local entry = entry_for(resource)
    view = { resource = resource, state = state or {} }
    mounted[resource], views[id], entry.states[id] = entry, view, view.state
    return view
  end

  local function check_window(resource, session)
    local entry = entry_for(resource)
    assert(not entry.disposed, "resource disposed")
    assert(not session or not entry.session or entry.session == session, "resource belongs to another session")
  end
  lent.check_window = check_window

  local guards = setmetatable({}, { __mode = "k" })

  function windows.track(spec, validate)
    check_window(spec.resource)
    tracked[spec.key], guards[spec] = spec, validate
  end

  function windows.untrack(spec)
    if tracked[spec.key] == spec then tracked[spec.key] = nil end
    guards[spec] = nil
  end

  function windows.set_resource(id, resource, state)
    local win = assert(windows.get(id), "window closed")
    local primary = documents.buffer(resource)
    if primary then resource = primary.resource end
    if resource == win.resource and (not primary or primary == win.primary) then return end
    check_window(resource, windows.session())
    local spec = tracked[win.group]
    if spec and guards[spec] then guards[spec](resource) end
    request {
      action = "set_resource", id = id, resource = resource,
      mounted = function()
        attach(id, resource, state).primary = primary
        if spec then spec.resource = resource end
      end,
    }
  end

  local function placement(opts)
    assert((opts.split and 1 or 0) + (opts.float and 1 or 0) + (opts.maximized and 1 or 0) <= 1,
      "choose one placement")
    assert(not opts.split or opts.split == "right" or opts.split == "down", "expected right or down")
    return opts.float and "float" or opts.maximized and "maximized" or opts.split
  end

  function windows.place(id, opts)
    local mode = assert(placement(opts), "expected a placement")
    layout(function()
      local win, owner = windows.get(id), ui.layout_owner
      assert(win and owner and owner.place and owner.place(win, mode), "No sibling to move beside")
    end)
  end

  function windows.move(mode)
    assert(mode == "right" or mode == "down" or mode == "float" or mode == "tab", "invalid window move")
    local win, owner = windows.current(), ui.layout_owner
    local placed = win and owner and owner.place and owner.place(win, mode)
    if placed == nil then return naive.notify("Focus a workspace window") end
    if not placed then naive.notify("No sibling to move beside") end
  end

  function windows.open(resource, opts)
    opts = opts or {}
    local primary = documents.buffer(resource)
    if primary then resource = primary.resource end
    ---@cast resource Naive.WindowResource
    placement(opts)
    assert(not (opts.float and (opts.tab or opts.replace)), "a float needs a sibling")
    assert(not opts.float or primary, "expected a buffer for a floating window")
    assert(not (opts.tab and (opts.split or opts.replace)), "choose a tab, a split or a replacement")
    assert(not opts.state or type(opts.state) == "table", "expected initial window state")
    assert(opts.focus == nil or type(opts.focus) == "boolean", "expected a boolean for focus")
    assert(opts.origin == nil or type(opts.origin) == "string", "expected a string for origin")
    local target_session = opts.session or windows.session()
    check_window(resource, target_session)
    if
      opts.reuse
      and not opts.split
      and opts.focus ~= false
      and not opts.origin
      and target_session == windows.session()
    then
      local win = windows.find { resource = resource, primary = primary }
      if win then return windows.focus(win.id) end
    end
    layout(function()
      local owner = ui.layout_owner
      assert(owner and owner.open and owner.open(resource, opts, primary), "Layout does not accept new windows")
    end)
  end

  function windows.visible(id)
    if views[id] then return views[id].visible == true end
    local win = lent.windows and windows.get(id)
    return win ~= nil and win.visible
  end

  local restart = require("naive.resources_restart")(provider_for, specs, views, enter_owner)
  lent.resources = { pack = restart.pack, unpack = restart.unpack }

  function lent.finish_windows(live, retained, session, drawn, frames, composed)
    local visible_resources = {}
    for id, resource in pairs(live) do
      local view = attach(id, resource)
      view.visible = drawn[id] == true
      if view.visible then visible_resources[resource] = true end
    end
    for id, view in pairs(views) do
      if not live[id] then detach(id, view) end
    end
    local pins = documents.publish(live, drawn, frames, mounted, visible_resources, composed)
    for _, spec in pairs(tracked) do pins[spec.resource] = true end
    for resource, entry in pairs(mounted) do
      local visible = visible_resources[resource] == true
      if visible ~= entry.visible then
        entry.visible = visible
        local visibility = entry.visibility
        if visibility then lent.state.publish(visibility, visible) end
        entry.events.emit(visible and "visible" or "hidden", { resource = resource })
      end
      if not next(entry.states) and not pins[resource] and not retained(resource) then
        mounted[resource] = nil
        if entry.key then
          named[entry.key], entry.disposed = nil, true
          documents.dispose(entry)
        end
        local scope = entry.scope
        entry.scope = nil
        if scope then naive.defer(0, function() scope:close() end) end
        entry.events.emit("dispose", { resource = resource })
      end
    end
    if composed then
      lent.state.finish_demands()
      lent.workspace.present(session and session.id)
    end
    if session then restart.resume(session) end
  end

  local function key(win, name)
    return "@window:" .. win.id .. ":" .. name
  end

  local function prepare(win)
    decorate(win)
    local pane = tracked[win.group]
    local view = attach(win.id, win.resource, pane and pane.initial)
    if pane then
      if pane.primary then view.primary = pane.primary end
      pane.initial, pane.primary, pane.saved = nil, nil, nil
    end
    view.group, view.width, view.height = win.group, win.width, win.height
    win.primary = view.primary
    win.uri, win.state, win.key = win.resource.uri, view.state, key
    windows.reading(win)
    local render = specs[win.resource].spec.render
    win.view = function(_, document)
      assert(win.view and (document or render), "call win:view() once per window")
      if document then
        assert(document.kind == "document" and document.buffer.resource == win.resource, "expected a document of this resource")
        win.view = nil
        document._window = win.id
        return document
      end
      local draw = render
      render = nil
      local node = draw(win)
      win.view = nil
      return node
    end
  end

  local function default_view(win)
    return win:view()
  end

  function lent.prepare_window(win, ctx, scopes, scope)
    local peers = scope and scopes[scope] or {}
    if scope then scopes[scope] = peers end
    win.context = ctx
    prepare(win)
    peers[#peers + 1] = win
    return peers
  end

  function lent.render_window(render, win, peers)
    local node = lent.track(false, render or default_view, win, peers)
    assert(not win.view, "a split layout must include win:view()")
    return node
  end

  M.register("anonymous", { open = function(uri) return anonymous[uri] end })
  require("naive.native_resources")(M)
  if naive.role ~= "daemon" then
    workspace = require("naive.tabpages")
    function ui.compose(ctx)
      local owner = ui.layout_owner
      local compose = owner and (owner.compose or ui.root()) or workspace.compose
      return lent.track(true, compose, ctx)
    end
  end
  return M, workspace
end
