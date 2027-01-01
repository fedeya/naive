local ui, windows = naive.ui, naive.windows
local M, Tree = {}, {}
Tree.__index = Tree

local function find(node, match, path)
  if not node then
    return
  end
  if match(node) then
    return node, path
  end
  for i, child in ipairs(node.children or {}) do
    path[#path + 1] = { parent = node, index = i }
    local hit = find(child, match, path)
    if hit then
      return hit, path
    end
    path[#path] = nil
  end
end

local function locate(root, key)
  return find(root, function(n)
    return n.key == key
  end, {})
end

function Tree:get(key)
  if not key then
    return
  end
  local node = locate(self.root, key)
  return node
end

function Tree:group(name)
  local node = find(self.root, function(n)
    return n.kind == "tabs" and n.name == name
  end, {})
  return node
end

local function selected(node)
  while node.children do
    node = node.children[node.active]
  end
  return node
end

local function current(tree)
  local win = windows.current()
  return win and tree:get(win.group) or selected(tree.root)
end

function Tree:parent(key, kind)
  local _, path = locate(self.root, key)
  if not path then return end
  for i = #path, 1, -1 do
    local step = path[i]
    if not kind or step.parent.kind == kind then return step.parent, step.index end
  end
end

local function enclosing(tree)
  if not tree.root then
    return
  end
  local win = windows.current()
  local _, path = locate(tree.root, win and win.group)
  if not path then
    if tree.root.kind == "tabs" then
      return tree.root
    end
    return
  end
  for i = #path, 1, -1 do
    local parent = path[i].parent
    if parent.kind == "tabs" then
      return parent
    end
  end
end

local function activate(node, index)
  if node.active == index then
    return
  end
  if node.kind == "tabs" then
    node.history = node.active
  end
  node.active = index
end

local function remember(tree)
  local win = windows.current()
  if not win then
    return
  end
  local _, path = locate(tree.root, win.group)
  for _, step in ipairs(path or {}) do
    if step.parent.kind ~= "tabs" then
      step.parent.active = step.index
    end
  end
end

function Tree:activate(key)
  local node, path = locate(self.root, key)
  if not node or not path then
    return
  end
  local leaf = selected(node)
  for _, step in ipairs(path) do
    activate(step.parent, step.index)
  end
  if self.zoomed and not locate(self:get(self.zoomed), leaf.key) then
    self.zoomed = nil
  end
  return leaf
end

function Tree:focus(key)
  remember(self)
  local leaf = self:activate(key)
  if leaf then windows.focus_group(leaf.key) end
  return leaf
end

function Tree:select(index, key)
  local group = key and self:get(key) or (not key and enclosing(self))
  if group and group.kind == "tabs" and group.children[index] then
    return self:focus(group.children[index].key)
  end
end

local function navigate(tree, delta)
  local group = enclosing(tree)
  if group then
    local index = delta and (group.active - 1 + delta) % #group.children + 1 or group.history
    if index then
      return tree:select(index, group.key)
    end
  end
end

function Tree:next()
  return navigate(self, 1)
end
function Tree:previous()
  return navigate(self, -1)
end
function Tree:last()
  return navigate(self)
end

local function assign_key(tree, node, keys)
  if not node.key then
    repeat
      tree.serial = tree.serial + 1
      node.key = tree.prefix .. ":" .. tree.serial
    until not keys[node.key] and not tree:get(node.key)
  end
  assert(node.key ~= "" and not keys[node.key] and not tree:get(node.key), "duplicate or empty pane key")
  keys[node.key] = true
end

local function prepare(tree, node, keys, names)
  keys, names = keys or {}, names or {}
  assign_key(tree, node, keys)
  if node.kind == "window" then
    assert(node.resource and not node.children, "expected a window resource")
    return node
  end
  local count = #node.children
  if node.kind == "tabs" then
    if node.name then
      assert(not names[node.name] and not tree:group(node.name), "duplicate tab group")
      names[node.name] = true
    end
  else
    assert((node.kind == "split" or node.kind == "overlay") and count == 2, "expected two panes")
    if node.kind == "split" then
      node.direction = node.direction or "right"
    end
  end
  node.active = node.active or (node.kind == "overlay" and 2 or 1)
  assert(node.children[node.active], "invalid active pane")
  for _, child in ipairs(node.children) do
    prepare(tree, child, keys, names)
  end
  return node
end

local function terminals(node, skip)
  if node == skip then
    return
  end
  if node.kind == "window" then
    if node.resource and node.resource.kind == "terminal" then
      return { [node.resource] = true }
    end
    return
  end
  local found
  for _, child in ipairs(node.children) do
    local set = terminals(child, skip)
    if set then
      found = found or {}
      for resource in pairs(set) do
        assert(node.kind == "tabs" or not found[resource], "duplicate terminal across panes")
        found[resource] = true
      end
    end
  end
  return found
end

local function check_destination(tree, target, child, tab, skip)
  local resources = terminals(child)
  if not resources then
    return
  end
  local function check(branch)
    for resource in pairs(terminals(branch, skip) or {}) do
      assert(not resources[resource], "duplicate terminal across panes")
    end
  end
  if not tab then
    check(target)
  end
  local _, path = locate(tree.root, target.key)
  for _, step in ipairs(path or {}) do
    if step.parent.kind ~= "tabs" then
      check(step.parent.children[3 - step.index])
    end
  end
end

local function track(tree, node)
  if node.kind == "window" then
    windows.track(node, function(resource)
      check_destination(tree, node, { kind = "window", resource = resource }, true)
    end)
  else
    for _, child in ipairs(node.children) do
      track(tree, child)
    end
  end
end

function Tree:set_resource(key, resource, opts)
  local node = self:get(key)
  assert(node and node.kind == "window", "expected window")
  check_destination(self, node, { kind = "window", resource = resource }, true)
  local win = windows.find { group = key }
  if win then
    windows.set_resource(win.id, resource)
  end
  naive.after_action(function()
    node.resource = resource
    for _, field in ipairs {
      "title",
      "follow",
      "projection",
      "render",
      "min_width",
      "min_height",
      "reveal",
    } do
      if opts and opts[field] ~= nil then
        node[field] = opts[field]
      end
    end
  end)
  ui.redraw()
end

---@param prefix string
---@param root? Naive.Pane
---@return Naive.PaneTree
function M.new(prefix, root)
  local tree = setmetatable({ prefix = prefix, serial = 0, rules = {} }, Tree)
  if root then
    tree.root = prepare(tree, root)
    terminals(root)
    track(tree, root)
  end
  return tree
end

local function replace(tree, path, node)
  local step = path[#path]
  if step then
    step.parent.children[step.index] = node
  else
    tree.root = node
  end
end

local function retire(node)
  if node.kind == "window" then
    windows.untrack(node)
    if windows.resource(node.key) then
      windows.release(node.key)
    end
  end
  for _, child in ipairs(node.children or {}) do
    retire(child)
  end
  if node.kind == "split" then
    windows.release_split(node.key)
  end
end

local function detach(tree, path, release)
  local step = table.remove(path)
  if not step then
    tree.root = nil
    return
  end
  local parent, index = step.parent, step.index
  local items = parent.children
  table.remove(items, index)
  if parent.kind ~= "tabs" then
    if parent.kind == "split" then
      (release or windows.release_split)(parent.key)
    end
    replace(tree, path, items[1])
    if parent.kind == "overlay" then
      local zoom = index == 2 and parent.return_zoom or nil
      if tree.zoomed == parent.key then tree.zoomed = zoom end
      local tab = path[1] and path[1].parent.children[path[1].index]
      if tab and tab.zoom == parent.key then tab.zoom = zoom end
    end
    return items[1]
  end
  if #items == 0 then
    return detach(tree, path, release)
  end
  local function adjust(i)
    if i and i ~= index then
      return i > index and i - 1 or i
    end
  end
  local active, history = adjust(parent.active), adjust(parent.history)
  parent.active = active or math.min(index, #items)
  parent.history = active and history or nil
  if not active and parent == tree.root then tree.zoomed = items[parent.active].zoom end
  return items[parent.active]
end

local function can_zoom(tree, key)
  local _, path = locate(tree.root, key)
  for _, step in ipairs(path or {}) do
    local kind = step.parent.kind
    if kind == "split" or kind == "overlay" then return true end
  end
  return false
end

local function repair_zoom(tree)
  if tree.zoomed and not can_zoom(tree, tree.zoomed) then tree.zoomed = nil end
  for _, item in ipairs(tree.root and tree.root.children or {}) do
    if item.zoom and (not locate(item, item.zoom) or not can_zoom(tree, item.zoom)) then item.zoom = nil end
  end
end

function Tree:forget(key, release)
  local node, path = locate(self.root, key)
  if not node then return end
  windows.untrack(node)
  local survivor = detach(self, path, release)
  repair_zoom(self)
  return survivor
end

function Tree:close(key)
  if not self.root then
    return
  end
  if not key then
    local group = enclosing(self)
    key = (group and group.children[group.active] or current(self)).key
  end
  local node, path = locate(self.root, key)
  if not node then
    return
  end
  local focused = windows.current()
  local closing_focus = focused and locate(node, focused.group)
  retire(node)
  local survivor = detach(self, path)
  repair_zoom(self)
  if survivor and closing_focus then
    return self:focus(survivor.key)
  end
  ui.redraw()
end

local function reveal_background(tree, node)
  local _, path = locate(tree.root, node.key)
  if not path then
    return selected(node)
  end
  local focused = windows.current()
  local focused_key = focused and focused.group or nil
  for i = #path, 1, -1 do
    local step = path[i]
    if
      step.parent.kind == "tabs"
      and step.parent ~= tree.root
      and not (focused_key and locate(step.parent, focused_key))
    then
      activate(step.parent, step.index)
    end
  end
  ui.redraw()
  return selected(node)
end

local function insert(tree, target, child, opts, moving, external)
  local tab = opts.group ~= nil
  check_destination(tree, target, child, tab, moving and child)
  local pair
  if not tab then
    assert(not opts.split or opts.split == "right" or opts.split == "down", "invalid split direction")
    pair = {
      kind = opts.overlay and "overlay" or "split",
      children = { target, child },
      active = opts.focus == false and 1 or 2,
      direction = opts.split or "right",
      size = opts.size,
      sizing = opts.sizing,
    }
    assign_key(tree, pair, {})
  end
  if moving then
    detach(tree, moving)
  elseif child.resource or child.children then
    track(tree, child)
  end
  if pair then
    local _, path = locate(tree.root, target.key)
    replace(tree, path, pair)
    if opts.overlay and tree.zoomed == target.key and opts.focus ~= false then
      pair.return_zoom, tree.zoomed = tree.zoomed, pair.key
    end
  else
    table.insert(target.children, child)
  end
  if moving then repair_zoom(tree) end
  if opts.focus == false then return reveal_background(tree, child) end
  if external then return tree:activate(child.key) end
  return tree:focus(child.key)
end

function Tree:bind(key, resource)
  local node = assert(self:get(key))
  assert(node.kind == "window" and not node.resource, "expected an unbound window")
  check_destination(self, node, { kind = "window", resource = resource }, true)
  node.resource = resource
  track(self, node)
end

function Tree:adopt(key, target, direction, resource)
  assert(not self:get(key), "duplicate pane key")
  local child = { kind = "window", key = key, resource = resource }
  if not self.root then
    if resource then track(self, child) end
    self.root = { kind = "tabs", key = self.prefix .. ":tabs", name = "session", active = 1, children = { child } }
    return child
  end
  if target then assert(self:get(target), "unknown target") end
  return insert(self, self:get(target) or self.root, child,
    { group = not target and self.root.name or nil, split = direction }, nil, true)
end

function Tree:split(target, subtree, opts)
  opts = opts or {}
  local node = assert(self:get(target), "unknown target")
  return insert(self, node, prepare(self, subtree), { split = opts.split, size = opts.size, sizing = opts.sizing })
end

function Tree:overlay(target, subtree)
  local node = assert(self:get(target), "unknown target")
  return insert(self, node, prepare(self, subtree), { overlay = true })
end

function Tree:move(key, opts)
  local node, path = locate(self.root, key)
  assert(node and path and #path > 0, "expected a non-root pane")
  local group = opts.group and self:group(opts.group)
  local target = group or self:get(opts.target)
  assert(target and not locate(node, target.key), "invalid move destination")
  if opts.group then
    assert(group, "unknown tab group")
  end
  local parent = path[#path].parent
  if parent == group then
    return self:focus(key)
  end
  for i = #path, 1, -1 do
    local step = path[i]
    local ancestor = step.parent
    if ancestor.kind == "tabs" then
      if #ancestor.children > 1 then
        break
      end
      assert(ancestor ~= target, "destination would be removed")
    else
      if ancestor == target then
        target = ancestor.children[3 - step.index]
      end
      break
    end
  end
  return insert(self, target, node, opts, path)
end

local function split_size(node, invert)
  local size, sizing = windows.split_size(node.key)
  if not size then size, sizing = node.size, node.sizing end
  if invert and size and size < 1 and sizing ~= "cells" then
    return 1 - size, sizing, true
  end
  return size, sizing
end

function Tree:place(key, mode)
  local node, path = locate(self.root, key)
  if not node or not path then return false end
  if mode == "maximized" then
    self:focus(key)
    self.zoomed = key
    return true
  end
  local step = path[#path]
  if not step then return false end
  local parent, index = step.parent, step.index
  if mode == "tab" then
    local group = self:parent(key, "tabs")
    if not group then
      group = { kind = "tabs", active = 1, children = { self.root } }
      assign_key(self, group, {})
      self.root = group
      table.insert(path, 1, { parent = group, index = 1 })
    end
    if group == parent then
      self:focus(key)
    else
      insert(self, group, node, { group = group.key }, path)
    end
  else
    local sibling = 3 - index
    if parent.kind == "tabs" then
      sibling = parent.history or (index == 1 and 2 or index - 1)
    end
    local target = parent.children[sibling]
    if not target or target == node then return false end
    local opts = {}
    if mode == "float" then
      opts.overlay = true
    else
      assert(mode == "right" or mode == "down", "invalid placement")
      opts.split = mode
      if parent.kind == "split" then opts.size, opts.sizing = split_size(parent, index == 1) end
    end
    insert(self, target, node, opts, path)
  end
  self.zoomed = nil
  return true
end

function Tree:swap(key)
  local node = self:get(key)
  assert(node and node.kind == "split", "expected split")
  local size, sizing, inverted = split_size(node, true)
  if inverted then
    windows.release_split(node.key)
    node.size, node.sizing = size, sizing
  end
  local items = node.children
  items[1], items[2] = items[2], items[1]
  node.active = 3 - node.active
  ui.redraw()
end

function Tree:zoom(key)
  if self.zoomed then
    self.zoomed = nil
    ui.redraw()
    return
  end
  if not self.root then
    return
  end
  key = key or current(self).key
  if self:focus(key) then
    self.zoomed = key
  end
end

function Tree:register(rule)
  local entry = { route = rule }
  table.insert(self.rules, entry)
  return function()
    for i, item in ipairs(self.rules) do
      if item == entry then
        table.remove(self.rules, i)
        return
      end
    end
  end
end

local function route(tree, resource, opts)
  local request = {
    resource = resource,
    uri = resource.uri,
    kind = resource.kind,
    source = opts.source or (not opts.background and windows.current()) or nil,
    session = opts.session or windows.session(),
    split = opts.split,
    overlay = opts.overlay,
    focus = opts.focus,
    origin = opts.origin,
  }
  local placement = {}
  for _, rule in ipairs(tree.rules) do
    local result = rule.route(request)
    if result == false then
      return false, request.source
    end
    if result then
      for k, v in pairs(result) do
        placement[k] = v
      end
      break
    end
  end
  local ruled_focus = placement.focus
  for k, v in pairs(opts) do
    placement[k] = v
  end
  if ruled_focus ~= nil then
    placement.focus = ruled_focus
  end
  if opts.background then
    placement.focus = false
  end
  if opts.target then
    placement.group, placement.overlay, placement.split = nil, opts.overlay, opts.split
    placement.direction = nil
  end
  if opts.split then
    placement.overlay = nil
  end
  return placement, request.source
end

local function finish_existing(tree, node, focus)
  if focus == false then
    return reveal_background(tree, node)
  end
  return tree:focus(node.key)
end

function Tree:open(resource, opts)
  local placement, source = route(self, resource, opts or {})
  if placement == false then
    return nil
  end
  if resource.kind == "terminal" and not placement.duplicate then
    local existing = find(self.root, function(n)
      return n.resource == resource
    end, {})
    if existing then
      return finish_existing(self, existing, placement.focus)
    end
  end
  local name = placement.group
  local group = name and self:group(name)
  local explicit = placement.split or placement.overlay
  if group and not explicit and not placement.duplicate then
    local hit
    for _, tab in ipairs(group.children) do
      if tab.resource == resource then
        hit = tab
        break
      end
    end
    hit = hit or find(group, function(n)
      return n.resource == resource
    end, {})
    if hit then
      return finish_existing(self, hit, placement.focus)
    end
  end
  if placement.reuse and not explicit and not placement.duplicate then
    local existing = find(self.root, function(n)
      return n.resource == resource and (not placement.primary or n.primary == placement.primary)
    end, {})
    if existing then
      return finish_existing(self, existing, placement.focus)
    end
  end
  local leaf = prepare(self, {
    kind = "window",
    resource = resource,
    title = placement.title,
    follow = placement.follow,
    reveal = placement.reveal,
    projection = placement.projection,
    render = placement.render,
    min_width = placement.min_width,
    min_height = placement.min_height,
  })
  if group and not explicit then
    return insert(self, group, leaf, placement)
  end
  local child = leaf
  if name and not explicit then
    child = { kind = "tabs", name = name, children = { leaf }, active = 1 }
    assign_key(self, child, {})
  end
  if not self.root then
    track(self, child)
    self.root = child
    if placement.focus == false then
      ui.redraw()
      return leaf
    end
    return self:focus(leaf.key)
  end
  local target = (opts and opts.target)
    or (group and group.children[group.active].key)
    or placement.target
    or (opts and opts.fallback and self:get(opts.fallback) and opts.fallback)
    or (source and self:get(source.group) and source.group)
    or current(self).key
  placement.split = placement.split or placement.direction
  placement.group = nil
  return insert(self, assert(self:get(target), "unknown target"), child, placement)
end

local function copy(node, transform)
  if not node then
    return
  end
  local result = {}
  for k, v in pairs(node) do
    result[k] = v
  end
  if node.children then
    if type(result.bar) == "function" then
      result.bar = nil
    end
    result.children = {}
    for i, child in ipairs(node.children) do
      result.children[i] = copy(child, transform)
    end
  else
    transform(result)
  end
  return result
end

function Tree:save(encode)
  return {
    prefix = self.prefix,
    serial = self.serial,
    zoomed = self.zoomed,
    root = copy(self.root, function(leaf)
      leaf.resource = encode and encode(leaf) or leaf.resource.uri
      leaf.projection, leaf.render = nil, nil
    end),
  }
end

---@param state Naive.PaneSnapshot
---@param decode fun(leaf: table): Naive.WindowResource
---@return Naive.PaneTree
function M.restore(state, decode)
  local tree = M.new(
    state.prefix,
    copy(state.root, function(leaf)
      leaf.resource = decode(leaf)
    end)
  )
  tree.serial, tree.zoomed = state.serial, state.zoomed
  return tree
end

local function label(node)
  if node.label and node.label ~= "" then return node.label end
  while node.kind == "split" and not node.title do
    node = node.children[1]
  end
  if node.title then
    return node.title
  end
  local leaf = selected(node)
  return leaf.title or naive.resources.title(leaf.resource)
end

local tab_bar = require("naive.ui.tab_bar")

local function bar(tree, group)
  return tab_bar(group.key, group.children, group.active, label, function(item)
    if tree:get(item.key) == item then tree:focus(item.key) end
  end)
end

local function measure(node, ctx, opts)
  local plan = { node = node }
  if node.kind == "window" then
    plan.focused = ctx.focused_group == node.key
    plan.width = math.max(1, node.min_width or 12)
    plan.height = math.max(1, node.min_height or 4)
  elseif node.kind == "tabs" then
    local child = measure(node.children[node.active], ctx, opts)
    plan.child, plan.focused = child, child.focused
    plan.bar = node.bar ~= false and (node.bar or #node.children > 1 or opts.show_single)
    plan.width, plan.height = child.width, child.height + (plan.bar and 1 or 0)
  else
    local a, b = measure(node.children[1], ctx, opts), measure(node.children[2], ctx, opts)
    plan.first, plan.second, plan.focused = a, b, a.focused or b.focused
    plan.width, plan.height = math.max(a.width, b.width), math.max(a.height, b.height)
    if node.kind == "overlay" then
      plan.width = math.max(a.width, math.ceil(b.width * 1.25))
      plan.height = math.max(a.height, math.ceil(b.height * 1.25))
    elseif node.direction == "right" then
      plan.width = a.width + b.width + 1
    else
      plan.height = a.height + b.height + 1
    end
  end
  plan.width = math.max(plan.width, node.min_width or 1)
  return plan
end

local function draw(tree, plan, width, height, scope)
  local node = plan.node
  if node.kind == "window" then
    return ui.windows {
      key = node.key,
      resource = node.resource,
      scope = scope,
      reveal = node.reveal,
      title = node.title,
      follow = node.follow,
      projection = node.projection,
      render = node.render or scope.render,
    }
  end
  if node.kind == "tabs" then
    if plan.bar and height > 1 then
      local header
      if node == tree.root and scope.header then
        header = scope.header
      elseif type(node.bar) == "function" then
        header = node.bar(node, function(index)
          if tree:get(node.key) == node then
            tree:select(index, node.key)
          end
        end)
        header.height = 1
      else
        header = bar(tree, node)
      end
      return ui.column { header, draw(tree, plan.child, width, height - 1, scope) }
    end
    return draw(tree, plan.child, width, height, scope)
  end
  local a, b = plan.first, plan.second
  if plan.width > width or plan.height > height then
    local first = a.focused or (not b.focused and node.active == 1)
    return draw(tree, first and a or b, width, height, scope)
  end
  local first = draw(tree, a, a.width, a.height, scope)
  local second = draw(tree, b, b.width, b.height, scope)
  if node.kind == "overlay" then
    return ui.overlay { first, second }
  end
  local axis = node.direction == "right" and "width" or "height"
  return ui.split {
    key = node.key,
    direction = node.direction,
    size = node.size,
    sizing = node.sizing,
    min_first = a[axis],
    min_second = b[axis],
    first,
    second,
  }
end

function Tree:minima(ctx, opts)
  local node = self:get(self.zoomed) or self.root
  if not node then
    return 1, 1
  end
  local plan = measure(node, ctx, opts or {})
  return plan.width, plan.height
end

function Tree:render(ctx, opts)
  opts = opts or {}
  local node = self:get(self.zoomed) or self.root
  if not node then
    return ui.responsive(function()
      return ui.text("")
    end)
  end
  local plan = measure(node, ctx, opts)
  return ui.responsive(function(width, height)
    return draw(self, plan, math.min(width, opts.width or width), math.min(height, opts.height or height), { render = opts.render, header = opts.header })
  end)
end

return M
