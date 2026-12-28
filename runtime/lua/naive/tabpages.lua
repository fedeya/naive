local panes = require("naive.panes")
local ui, windows = naive.ui, naive.windows
local M, sessions, rules = {}, {}, {}
local selected, entering
local half_toward_second = 0.5 - 0.25 / 65535
local function root_key(id) return "workspace:" .. id end

local function walk(node, visit, split)
  if not node then return end
  visit(node, split)
  if node.kind == "split" then split = node end
  for _, child in ipairs(node.children or {}) do walk(child, visit, split) end
end

local function route(request)
  for i = #rules, 1, -1 do
    local placement = rules[i](request)
    if placement then return placement end
  end
end

function M.register(rule)
  table.insert(rules, rule)
  return function()
    for i, item in ipairs(rules) do
      if item == rule then table.remove(rules, i) break end
    end
  end
end

M.remove_context = M.register(function(req)
  if not req.split and not req.overlay and (req.uri:match("^github://") or req.uri:match("^epic://")) then
    return { group = "context", direction = "right" }
  end
end)

function M.install(render, tab)
  ui.root(function(ctx)
    ui.layout_owner = M
    return render(ctx)
  end, M)
  ui.window_tab = tab
end

function M.bundled()
  return ui.layout_owner == M
end

function M.restore(id, tree)
  tree:register(route)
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
  return sessions[id or selected]
end

local function locate(key)
  for id, tree in pairs(sessions) do
    if tree:get(key) then return tree, id end
  end
end

local function group(id, home)
  local tree = M.tree(id)
  if not tree then return end
  local win = not home and not id and windows.current()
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

naive.sessions.on_delete(function(id)
  local tree, release = sessions[id], {}
  sessions[id] = nil
  if selected == id then selected = nil end
  walk(tree and tree.root, function(node)
    if node.kind == "window" then
      windows.untrack(node)
      table.insert(release, node.key)
    elseif node.kind == "split" then
      naive.defer(0, function() windows.release_split(node.key) end)
    end
  end)
  return release
end)

naive.sessions.on_enter(function(session)
  local id = session.id
  selected, entering = id, true
  if not sessions[id] and naive.g.default_tab == "shell"
    and not session.parent and not session.saved and session.turns == 0
    and not session.has_draft and not session.backend then
    return {}
  end
  state(id)
  return not M.shell_only(id)
end)

windows.handles_split(function(key, candidate)
  local tree = M.bundled() and locate(key)
  return tree and (not candidate or tree:get(candidate) ~= nil) or false
end)

windows.on_open(function(id, key, startup, target, direction)
  local tree, owner = locate(key)
  selected = owner or (startup and id) or selected or id
  tree = tree or state(selected, startup)
  if startup and tree.root and #tree.root.children == 1 and tree.root.children[1].key == root_key(id) then
    tree:forget(root_key(id))
  end
  if not tree:activate(key) then tree:adopt(key, target, direction) end
  ui.redraw()
end)

local function repair_zoom(tree)
  if tree.zoomed and not tree:parent(tree.zoomed, "split") then tree.zoomed = nil end
  for _, item in ipairs(tree.root and tree.root.children or {}) do
    if item.zoom and not tree:parent(item.zoom, "split") then item.zoom = nil end
  end
end

windows.on_close(function(_, key)
  local tree, id = locate(key)
  if not tree then return end
  tree:forget(key, function(split)
    naive.defer(0, function() windows.release_split(split) end)
  end)
  repair_zoom(tree)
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

naive.terminals.on_toggle(function(id)
  local tree = state(selected or id)
  local set = tree.root
  local item = set.children[set.history or (set.active == 1 and 2 or 1)]
  if item then select_item(tree, item, true) end
end)

function M.key(id)
  local set = group(id, true)
  if set then return tab_key(set.children[set.active], id) end
end

function M.workspace(ctx)
  local id = selected or ctx.active
  for _, session in ipairs(ctx.sessions) do
    if session.id == id then return home_key(id), session.conversation end
  end
  return home_key(ctx.active), ctx.session.conversation
end

function ui.compose(ctx)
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
    if M.bundled() and tree.root.children[tree.root.active].kind ~= "window" then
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
      tree.root.children[tree.root.active].zoom = tree.zoomed
    end
  end
  ui.layout_owner = nil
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

function M.render(ctx, render, bar)
  ui.layout_owner = M
  local tree = M.tree()
  walk(tree.root, function(node, split)
    if node.kind == "window" then
      if split and node.split_min_width then
        split.child_min_width = math.max(split.child_min_width or 0, node.split_min_width)
      end
      node.min_width, node.min_height = node.min_width or 12, node.min_height or 4
    elseif node.kind == "split" then
      node.child_min_width = nil
      node.size = node.size or half_toward_second
    elseif node.kind == "tabs" then
      node.bar = nil
      if node.hidden then node.bar = false end
    end
  end)
  tree.root.bar = not not bar
  return tree:render(ctx, { render = render, header = bar or nil })
end

function M.current() local set = group() return set and set.active or 1 end
function M.count() local set = group() return set and #set.children or 1 end
function M.is_terminal()
  local win = windows.current()
  if win then return win.resource.kind == "terminal" end
  local key = M.key()
  local resource = key and windows.resource(key)
  return resource ~= nil and resource.kind == "terminal"
end

windows.on_reveal(function(win)
  local tree, id = locate(win.group)
  if tree then
    selected = id
    tree:focus(win.group)
  end
end)

function M.select(number, home)
  local set = group(nil, home)
  local item = set and set.children[number]
  if not set or not item then return naive.notify("No such tab") end
  select_item(M.tree(), item, false)
end

function M.last()
  local set = group()
  if set and set.history then M.select(set.history) end
end

function M.next() M.select(M.current() % M.count() + 1) end
function M.previous() M.select((M.current() - 2) % M.count() + 1) end

function M.agent()
  local id = selected or windows.session()
  if id == 0 then return naive.notify("Open a session first") end
  naive.sessions.edit()
  naive.after_action(function()
    local tree = state(id)
    if not tree:activate(home_key(id)) then tree:adopt(root_key(id)) end
    ui.redraw()
  end)
end

function M.close()
  local set, tree = group(), M.tree()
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
  repair_zoom(tree)
  if not tree.root then state(selected) naive.sessions.edit() end
end

function M.rename(name)
  local set = assert(group())
  local item = set.children[set.active]
  naive.after_action(function()
    ui.redraw()
    item.label = name:gsub("%c", " "):match("^%s*(.-)%s*$")
  end)
end

function M.toggle_bar()
  local set = assert(group())
  naive.after_action(function()
    set.hidden = not set.hidden
    ui.redraw()
  end)
end

function M.visible(id, home)
  local set = group(id, home)
  return set ~= nil and not set.hidden and #set.children > 1
end

function M.list(id, home)
  local set = group(id, home)
  if not set then return { { name = "", active = true } } end
  local items = {}
  for i, item in ipairs(set.children) do
    items[i] = { name = item.label or "", key = tab_key(item, id), active = i == set.active }
  end
  return items
end

function M.decorate(win)
  local tree, id = locate(win.group)
  if not tree then return end
  win.zoomed = tree.zoomed == win.group
  local parent = tree:parent(win.group)
  win.independent = parent == tree.root and win.group ~= home_key(id)
end

function M.open(resource, opts, primary)
  local tree = M.tree()
  if not tree or not tree.root then return false end
  if resource.kind == "terminal" then
    local live
    for _, term in ipairs(naive.terminals.list()) do
      if term.resource == resource then live = true break end
    end
    assert(live, "Terminal has exited")
    if not opts.tab and not opts.replace then
      local existing = windows.find { resource = resource }
      if existing and tree:get(existing.group) then
        windows.focus(existing.id)
        return true
      end
    end
  end
  local win = windows.current()
  if opts.replace then
    win = assert(windows.get(opts.replace), "window closed")
    if not tree:get(win.group) then return false end
    windows.set_resource(win.id, primary or resource, opts.state)
    tree:focus(win.group)
    return true
  end
  if win and not tree:get(win.group) then return false end
  local zoom = tree.zoomed
  local leaf = tree:open(resource, {
    target = (opts.split or opts.float) and win and win.group or nil,
    split = opts.split, overlay = opts.float, group = opts.tab and "session" or nil,
    duplicate = opts.tab, min_width = 12, min_height = 4,
  })
  leaf.initial, leaf.primary = opts.state or leaf.initial, primary or leaf.primary
  if opts.tab then M.opened(selected, leaf.key, false) end
  if opts.collapse_below then leaf.split_min_width = opts.collapse_below end
  if opts.maximized then tree.zoomed = leaf.key end
  if zoom and opts.float then
    local overlay = tree:parent(leaf.key)
    overlay.return_zoom = zoom
    tree.zoomed = overlay.key
  end
  return true
end

function M.close_window(id)
  local win = id and windows.get(id) or nil
  if not id then win = windows.current() end
  if not win then return false end
  local tree, owner = locate(win.group)
  if not tree then return false end
  local parent = tree:parent(win.group)
  if parent == tree.root and #parent.children == 1 and win.group == home_key(owner)
      and win.resource.kind == "conversation" then return false end
  tree:close(win.group)
  repair_zoom(tree)
  if parent.return_zoom and tree:get(parent.return_zoom) then tree.zoomed = parent.return_zoom end
  if not tree.root then state(owner) end
  return true
end

function M.action(action, moving)
  local win, tree = windows.current(), M.tree()
  if not win or not tree or not tree:get(win.group) then return false end
  local split = tree:parent(win.group, "split")
  if not split then return false end
  if action == "swap" then
    local size, sizing = windows.split_size(split.key)
    size, sizing = size or split.size, sizing or split.sizing
    if size and size < 1 and sizing ~= "cells" then
      windows.release_split(split.key)
      split.size = 1 - size
    end
    tree:swap(split.key)
  else
    if moving then
      naive.after_action(function() tree.pending_zoom = true end)
      return true
    end
    tree:zoom(win.group)
    tree.root.children[tree.root.active].zoom = tree.zoomed
  end
  return true
end

function M.place(id, mode)
  local win, tree = windows.get(id), M.tree()
  if not win or not tree or not tree:get(win.group) then return false end
  if mode == "maximized" then
    tree:focus(win.group)
    tree.zoomed = win.group
  else
    local parent, index = tree:parent(win.group)
    local target = parent.children[3-index]
    if parent.kind == "tabs" then
      target = parent.children[parent.history or (index == 1 and 2 or index - 1)]
    end
    if not target or target.key == win.group then return false end
    tree.zoomed = nil
    local size, sizing
    if parent.kind == "split" and mode ~= "float" then
      size, sizing = windows.split_size(parent.key)
      size, sizing = size or parent.size, sizing or parent.sizing
      if index == 1 and size and size < 1 then size = 1 - size end
    end
    tree:move(win.group, {
      target = target.key, overlay = mode == "float", split = mode ~= "float" and mode or nil,
      size = size, sizing = sizing,
    })
  end
  return true
end

function M.move(mode)
  local win, tree = windows.current(), M.tree()
  if not win or not M.bundled() or not tree:get(win.group) then return naive.notify("Focus a workspace window") end
  if mode == "tab" then
    local set = assert(group())
    tree.zoomed = nil
    return tree:move(win.group, { group = set.name })
  end
  if not M.place(win.id, mode) then naive.notify("No sibling to move beside") end
end

return M
