-- Resources can outlive every window. Only mounted resources are pinned.
-- Hidden windows stay in the client's split tree, with their own Lua state.
return function(allocate, request)
  local M, ui = {}, naive.ui
  local specs = setmetatable({}, { __mode = "k" })
  local mounted, views = {}, {}

  function M.create(spec)
    assert(type(spec.render) == "function", "expected render(win)")
    local resource = allocate()
    specs[resource] = spec
    return resource
  end

  function naive.windows.open(resource, opts)
    opts = opts or {}
    resource = mounted[resource.plugin] or resource
    assert(specs[resource], "expected a plugin resource")
    assert(not (opts.tab and (opts.split or opts.replace)), "choose a tab, a split or a replacement")
    assert(not opts.split or opts.split == "right" or opts.split == "down", "expected right or down")
    request {
      action = "open_plugin", resource = resource, tab = opts.tab, right = opts.split ~= "down",
      collapse_below = opts.collapse_below or 0, replace = opts.replace,
      mounted = function(id)
        mounted[resource.plugin] = resource
        views[id] = { resource = resource, state = {} }
      end,
    }
  end

  function naive.windows.close_view(id)
    request { action = "close_plugin", id = id }
  end

  function M.title(resource)
    local handle = mounted[resource.plugin]
    return handle and (specs[handle].title or "Plugin")
  end

  -- The snapshot includes hidden groups and background sessions. Clean up
  -- only retired IDs. Run callbacks in actions so they can cancel processes.
  function ui._sync_windows(live)
    local keep = {}
    for id, token in pairs(live) do
      keep[token] = true
      views[id] = views[id] or { resource = mounted[token], state = {} }
      views[id].visible = false
    end
    for id, view in pairs(views) do
      if not live[id] then
        views[id] = nil
        local close = specs[view.resource].on_close
        if close then naive.defer(0, function() close(id, view.state) end) end
      end
    end
    for token in pairs(mounted) do
      if not keep[token] then mounted[token] = nil end
    end
  end

  function naive.windows.visible(id)
    return views[id] ~= nil and views[id].visible
  end

  local function key(win, name)
    return "@window:" .. win.id .. ":" .. name
  end

  function M._render(win)
    local view = views[win.id]
    view.visible = true
    win.resource, win.state, win.key = view.resource, view.state, key
    return specs[view.resource].render(win)
  end

  return M
end
