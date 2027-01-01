local panes = require("naive.panes")
local ui, windows = naive.ui, naive.windows
local display = require("naive.display")
local M, sessions = {}, {}
local provider = { name = "naive.tabs" }
M.layout = provider
local workspace = { tabs = M, display = display.api }
local selected, entering
local half_toward_second = 0.5 - 0.25 / 65535
local function root_key(id) return "workspace:" .. id end

local function walk(node, visit)
  if not node then return end
  visit(node)
  for _, child in ipairs(node.children or {}) do walk(child, visit) end
end

function M.install(render, tab)
  ui.root(function(ctx)
    ui.layout_owner = ui.layout_owner or provider
    return render(ctx)
  end, provider)
  ui.window_tab = tab
end

function M.restore(id, tree)
  tree:register(display.route)
  sessions[id] = tree
  return tree
end

local function state(id, startup)
  local tree = sessions[id]
  if not tree then tree = M.restore(id, panes.new(root_key(id))) end
  if not tree.root and not startup then tree:adopt(root_key(id)) end
  return tree
end

function M.tree(id)
  if not id and ui.layout_owner and ui.layout_owner ~= provider then return end
  return sessions[id or selected]
end

local function locate(key)
  for id, tree in pairs(sessions) do
    if tree:get(key) then return tree, id end
  end
end

local function group(opts, id)
  local scope = opts and opts.scope or "focused"
  assert(scope == "root" or scope == "focused", "expected root or focused tab scope")
  local tree = M.tree(id)
  if not tree then return end
  local win = scope == "focused" and not id and windows.current()
  return (win and tree:parent(win.group, "tabs")) or tree.root
end

local function active(node)
  while node.children do node = node.children[node.active] end
  return node
end

local function home_key(id)
  local tree = sessions[id]
  local original = root_key(id)
  if not tree or tree:get(original) then return original end
  if tree.home and tree:get(tree.home) then return tree.home end
  tree.home = nil
  if tree.conversation then
    walk(tree.root, function(node)
      if not tree.home and node.resource == tree.conversation then tree.home = node.key end
    end)
  end
  return tree.home or original
end

local function tab_key(item, id)
  local tree = M.tree(id)
  local home = home_key(id or selected)
  local _, index = tree:parent(home, "tabs")
  if index and tree.root.children[index] == item then return end
  local key = active(item).key
  if key ~= home then return key end
end

function M.shell_only(id)
  local tree = sessions[id]
  return tree ~= nil and not tree:get(home_key(id))
end

local scope = naive.scope("tabpages", { clear = true, role = "client" })
local function hook(target, callback)
  scope:hook(target, function(event)
    if not ui.layout_owner or ui.layout_owner == provider then callback(event) end
  end)
end

scope:hook(naive.sessions.before_delete, function(event)
  local id = event.session_id
  local tree = sessions[id]
  sessions[id] = nil
  if selected == id then selected = nil end
  walk(tree and tree.root, function(node)
    if node.kind == "window" then
      windows.untrack(node)
      table.insert(event.release, node.key)
    elseif node.kind == "split" then
      naive.defer(0, function() windows.release_split(node.key) end)
    end
  end)
end)

scope:hook(naive.sessions.before_enter, function(event)
  local id = event.id
  selected, entering = id, true
  if ui.layout_owner and ui.layout_owner ~= provider then return end
  if not sessions[id] and naive.g.default_tab == "shell"
    and not event.parent and not event.saved and event.turns == 0
    and not event.has_draft and not event.backend then
    event.start = {}
    return
  end
  state(id)
  event.start = not M.shell_only(id)
end)

hook(windows.before_split, function(event)
  if event.handled then return end
  local tree = ui.layout_owner and locate(event.key)
  if tree and (not event.candidate or tree:get(event.candidate) ~= nil) then
    event.handled = true
  end
end)

hook(windows.open_group, function(event)
  local id, key, startup, target, direction = event.session, event.key, event.startup, event.target, event.direction
  local tree, owner = locate(key)
  selected = owner or (startup and id) or selected or id
  tree = tree or state(selected, startup)
  if startup and tree.root and #tree.root.children == 1 and tree.root.children[1].key == root_key(id) then
    tree:forget(root_key(id))
  end
  if not tree:activate(key) then tree:adopt(key, target, direction) end
  ui.redraw()
end)

hook(windows.close_group, function(event)
  local tree, id = locate(event.key)
  if not tree then return end
  tree:forget(event.key, function(split)
    naive.defer(0, function() windows.release_split(split) end)
  end)
  state(id)
  ui.redraw()
end)

local function select_item(tree, item, deferred)
  local leaf
  if deferred or not active(item).resource then
    leaf = tree:activate(item.key)
    if item.children then tree.restore_focus = leaf.key end
  else
    leaf = tree:focus(item.key)
  end
  if leaf and item.zoom and tree:get(item.zoom) then tree.zoomed = item.zoom end
  ui.redraw()
end

hook(naive.terminals.toggle, function(event)
  local tree = state(selected or event.session_id)
  local set = tree.root
  local item = set.children[set.history or (set.active == 1 and 2 or 1)]
  if item then select_item(tree, item, true) end
end)

function M.key(id)
  local set = group({ scope = "root" }, id)
  if set then return tab_key(set.children[set.active], id) end
end

function M.workspace(ctx)
  local id = selected or ctx.active
  for _, session in ipairs(ctx.sessions) do
    if session.id == id then return home_key(id), session.conversation end
  end
  return home_key(ctx.active), ctx.session.conversation
end

---@param ctx Naive.Context
local function compose(ctx)
  selected = selected or ctx.active or 0
  local tree = state(selected)
  local conversation = ctx.session and select(2, M.workspace(ctx))
  tree.conversation = conversation
  local home = home_key(selected)
  if entering then
    entering = nil
    local current = ctx.selected[active(tree.root).key]
    if current and current.session and current.session ~= selected then
      tree:activate(home)
      local original = ctx.selected[home]
      ctx.reveal_conversation = original and original.session and original.session ~= selected
    end
    if ui.layout_owner and tree.root.children[tree.root.active].kind ~= "window" then
      ctx.restore_group = active(tree.root).key
      ctx.focused_group = ctx.restore_group
    end
  end
  if tree.restore_focus then
    ctx.restore_group, ctx.focused_group = tree.restore_focus, tree.restore_focus
    tree.restore_focus = nil
  end
  local focused = tree:get(ctx.focused_group)
  if focused then
    local parent, index = tree:parent(focused.key)
    while parent do
      if parent.kind == "tabs" and parent.active ~= index then break end
      parent.active = index
      parent, index = tree:parent(parent.key)
    end
  end
  if tree.pending_zoom then
    tree.pending_zoom = nil
    local key = ctx.focused_group
    if tree:get(key) then
      if tree.zoomed then tree.zoomed = nil else tree.zoomed = key end
    end
  end
  tree.root.children[tree.root.active].zoom = tree.zoomed
  local key = M.key()
  walk(tree.root, function(node)
    if node.kind ~= "window" then return end
    if node.key == home then
      node.reveal = ctx.reveal_conversation
      if node.reveal then node.resource = conversation end
    end
    if not node.resource then
      local resource = node.key == home and conversation or ctx.windows[node.key]
      if resource then tree:bind(node.key, resource) end
    end
  end)
  if key then
    local resource = ctx.windows[key] or tree:get(key).resource
    return ui.window_tab(ctx, ui.windows { key = key, resource = resource, title = resource and naive.resources.title(resource) })
  end
  return ui.root()(ctx)
end

provider.compose = compose
workspace.compose = compose

function M.render(ctx, render, bar)
  ui.layout_owner = ui.layout_owner or provider
  local tree = M.tree()
  walk(tree.root, function(node)
    if node.kind == "split" then
      node.size = node.size or half_toward_second
    elseif node.kind == "tabs" then
      node.bar = nil
      if node.hidden then node.bar = false end
    end
  end)
  tree.root.bar = not not bar
  return tree:render(ctx, { render = render, header = bar or nil })
end

function M.current(opts) local set = group(opts) return set and set.active or 1 end
function M.count(opts) local set = group(opts) return set and #set.children or 1 end
function M.is_terminal()
  local win = windows.current()
  if win then return win.resource.kind == "terminal" end
  local key = M.key()
  local resource = key and windows.resource(key)
  return resource ~= nil and resource.kind == "terminal"
end

function provider.reveal(win)
  local tree, id = locate(win.group)
  if tree then
    selected = id
    tree:focus(win.group)
  end
end

local function select_tab(set, number)
  local item = set and set.children[number]
  if not set or not item then return naive.notify("No such tab") end
  if number ~= set.active then naive.locations.mark() end
  select_item(M.tree(), item, false)
end

function M.select(number, opts)
  select_tab(group(opts), number)
end

function M.last(opts)
  local set = group(opts)
  if set and set.history then select_tab(set, set.history) end
end

local function cycle(delta, opts)
  local set = group(opts)
  if not set then return end
  if #set.children == 1 then set = M.tree().root end
  local index = (set.active - 1 + delta) % #set.children + 1
  select_tab(set, index)
end

function M.next(opts) cycle(1, opts) end
function M.previous(opts) cycle(-1, opts) end

function M.agent()
  local id = selected or windows.session()
  if id == 0 then return naive.notify("Open a session first") end
  if M.key(id) then naive.locations.mark() end
  naive.sessions.edit()
  naive.after_action(function()
    local tree = state(id)
    if not tree:activate(home_key(id)) then tree:adopt(root_key(id)) end
    ui.redraw()
  end)
end

function M.close(opts)
  local set, tree = group(opts), M.tree()
  if not set then return naive.notify("The workspace tab stays open") end
  local item = set.children[set.active]
  if set == tree.root and not tab_key(item) and (selected == 0 or #set.children == 1) then
    return naive.notify("The workspace tab stays open")
  end
  if item.key == root_key(selected) then
    local next_item = set.children[set.active % #set.children + 1]
    tree:forget(item.key)
    select_item(tree, next_item, false)
    return
  end
  tree:close(item.key)
  if not tree.root then state(selected) naive.sessions.edit() end
end

function M.rename(name, opts)
  local set = assert(group(opts))
  local item = set.children[set.active]
  naive.after_action(function()
    ui.redraw()
    item.label = name:gsub("%c", " "):match("^%s*(.-)%s*$")
  end)
end

function M.toggle_bar(opts)
  local set = assert(group(opts))
  naive.after_action(function()
    set.hidden = not set.hidden
    ui.redraw()
  end)
end

local function listed_group(id, opts)
  if type(id) == "table" then opts, id = id, nil end
  return group(opts, id), id
end

function M.visible(id, opts)
  local set = listed_group(id, opts)
  return set ~= nil and not set.hidden and #set.children > 1
end

function M.list(id, opts)
  local set, session = listed_group(id, opts)
  if not set then return { { name = "", active = true } } end
  local items = {}
  for i, item in ipairs(set.children) do
    items[i] = { name = item.label or "", key = tab_key(item, session), active = i == set.active }
  end
  return items
end

function provider.decorate(win)
  local tree, id = locate(win.group)
  if not tree then return end
  win.zoomed = tree.zoomed == win.group
  local parent = tree:parent(win.group)
  if tree == M.tree() and parent and parent.kind == "tabs" then win.tab_group = parent.name end
  win.independent = parent == tree.root and win.group ~= home_key(id)
end

function provider.destination(resource)
  local placement = display.route {
    resource = resource, uri = resource.uri, kind = resource.kind,
    source = windows.current(), session = windows.session(),
  }
  return placement and placement.group
end

function provider.open(resource, opts, primary)
  local target_session = opts.session or selected
  local active_session = target_session == selected
  local tree
  if opts.session then
    local owner = naive.sessions.list({ id = target_session })[1]
    if not owner then return false end
    tree = state(target_session)
    local home = tree:get(home_key(target_session))
    if home and home.kind == "window" and not home.resource and owner.conversation then
      tree:bind(home.key, owner.conversation)
    end
  else
    tree = M.tree()
  end
  if not tree or not tree.root then return false end
  if resource.kind == "terminal" then
    local live
    for _, term in ipairs(naive.terminals.list()) do
      if term.resource == resource then live = true break end
    end
    assert(live, "Terminal has exited")
    if not opts.tab and not opts.replace and active_session and opts.focus ~= false and not opts.origin then
      local existing = windows.find { resource = resource }
      if existing and tree:get(existing.group) then
        windows.focus(existing.id)
        return true
      end
    end
  end
  local win = active_session and windows.current() or nil
  if opts.replace then
    win = assert(windows.get(opts.replace), "window closed")
    if not tree:get(win.group) then return false end
    windows.set_resource(win.id, primary or resource, opts.state)
    if active_session and opts.focus ~= false then tree:focus(win.group) end
    return true
  end
  if win and not tree:get(win.group) then
    if opts.session or opts.focus == false then
      win = nil
    else
      return false
    end
  end
  local explicit_target = (opts.split or opts.float) and win and win.group or nil
  local fallback
  if not explicit_target and not opts.tab and (opts.focus == false or not active_session) then
    local home = home_key(target_session)
    if tree:get(home) then fallback = home end
  end
  local leaf = tree:open(resource, {
    target = explicit_target,
    fallback = fallback,
    split = opts.split,
    overlay = opts.float,
    group = opts.tab and "session" or nil,
    duplicate = opts.tab,
    focus = opts.focus,
    origin = opts.origin,
    reuse = opts.reuse,
    primary = primary,
    session = target_session,
    source = win,
    background = not active_session,
  })
  if not leaf then return true end
  leaf.initial, leaf.primary = opts.state or leaf.initial, primary or leaf.primary
  if opts.tab then workspace.opened(target_session, leaf.key, false) end
  if opts.maximized and active_session and opts.focus ~= false then tree.zoomed = leaf.key end
  return true
end

function provider.close(win)
  local tree, owner = locate(win.group)
  if not tree then return false end
  local parent = tree:parent(win.group)
  if parent == tree.root and #parent.children == 1 and win.group == home_key(owner)
      and win.resource.kind == "conversation" then return false end
  tree:close(win.group)
  if not tree.root then state(owner) end
  return true
end

function provider.place(win, mode)
  local tree = M.tree()
  if not tree or not tree:get(win.group) then return nil end
  return tree:place(win.group, mode)
end

function provider.action(action, moving)
  local win, tree = windows.current(), M.tree()
  if not win or not tree or not tree:get(win.group) then return false end
  local split = tree:parent(win.group, "split")
  if not split then return false end
  if action == "swap" then
    tree:swap(split.key)
  else
    if moving then
      naive.after_action(function() tree.pending_zoom = true end)
      return true
    end
    tree:zoom(win.group)
  end
  return true
end

function provider.save(session, encode)
  local tree = M.tree(session.id)
  if not tree or not tree.root then return end
  local tabs = tree.root.children
  if #tabs == 1 and tabs[1].kind == "window" and not tabs[1].label
      and tabs[1].resource == session.conversation then return end
  local layout = tree:save(function(leaf)
    local token = encode(leaf)
    leaf.initial, leaf.primary, leaf.saved = nil, nil, nil
    return token
  end)
  local function sizes(node)
    if node.kind == "split" then
      local size, sizing = naive.windows.split_size(node.key)
      if size then node.size, node.sizing = size, sizing end
    end
    for _, child in ipairs(node.children or {}) do sizes(child) end
  end
  layout.home = tree.home
  sizes(layout.root)
  return layout
end

local function restored_keys(layout, workspace)
  local root, namespace = layout.root, layout.prefix
  assert(type(namespace) == "string" and namespace:match("^workspace:%d+$"))
  assert(math.type(layout.serial) == "integer" and layout.serial >= 0)
  assert(root.kind == "tabs" and root.name == "session" and root.key == namespace .. ":tabs")
  local keys, native = {}, {}
  local function check(node)
    local key = node.key
    assert(type(key) == "string" and not keys[key])
    if node ~= root then
      assert(key:match("^" .. namespace .. ":%d+$") or
        (node.kind == "window" and (key == namespace or key:match("^tab:%d+$"))))
    end
    keys[key] = key:gsub("^" .. namespace, workspace)
    if key:match("^tab:") then native[#native + 1] = key end
    if node.kind == "window" then
      assert(not node.children and type(node.resource) == "table")
      return
    end
    local children = node.children
    assert(type(children) == "table" and #children > 0)
    assert(node.kind == "tabs" or (#children == 2 and (node.kind == "overlay"
      or (node.kind == "split" and (node.direction == "right" or node.direction == "down")))))
    assert(math.type(node.active) == "integer" and children[node.active])
    assert(node.history == nil or (math.type(node.history) == "integer" and children[node.history]))
    for i = 1, #children do check(children[i]) end
  end
  check(root)
  for _, key in ipairs(native) do
    repeat
      assert(layout.serial < math.maxinteger)
      layout.serial = layout.serial + 1
    until not keys[namespace .. ":" .. layout.serial]
    keys[key] = workspace .. ":" .. layout.serial
  end
  return keys
end

function provider.restore(session, layout, decode)
  local workspace = "workspace:" .. session.id
  local keys = restored_keys(layout, workspace)
  local rebind
  local function prune(node)
    node.key, node.zoom, node.return_zoom = keys[node.key], keys[node.zoom], keys[node.return_zoom]
    if node.kind == "window" then
      local view, mount = decode(node.resource)
      if view then
        for field, value in pairs(view) do node[field] = value end
        if node.key == workspace then rebind = mount end
        return node
      end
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
  layout.root, layout.zoomed = prune(layout.root), keys[layout.zoomed]
  if not layout.root then return end
  layout.prefix = workspace
  local tree = panes.restore(layout, function(leaf) return leaf.resource end)
  if not tree:get(tree.zoomed) then tree.zoomed = nil end
  local home = tree:get(keys[layout.home])
  if home and home.resource == session.conversation then tree.home = home.key end
  if rebind then
    local mounted = windows.find { group = workspace }
    if mounted then rebind(mounted.id) end
  end
  M.restore(session.id, tree)
  local target = assert(tree.root)
  while target.children do target = target.children[target.active] end
  tree:focus(tree.zoomed or assert(target.key))
end

return workspace
