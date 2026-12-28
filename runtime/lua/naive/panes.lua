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

function Tree:focus(key)
  local node, path = locate(self.root, key)
  if not node or not path then
    return
  end
  local leaf = selected(node)
  windows.focus_group(leaf.key)
  for _, step in ipairs(path) do
    activate(step.parent, step.index)
  end
  if self.zoomed and not locate(self:get(self.zoomed), leaf.key) then
    self.zoomed = nil
  end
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
    tree.serial = tree.serial + 1
    node.key = tree.prefix .. ":" .. tree.serial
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

---@param prefix string
---@param root? Naive.Pane
---@return Naive.PaneTree
function M.new(prefix, root)
  local tree = setmetatable({ prefix = prefix, serial = 0, rules = {} }, Tree)
  if root then
    tree.root = prepare(tree, root)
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

local function wrap(tree, target, child, opts)
  local node, path = locate(tree.root, target)
  assert(node, "unknown target")
  local pair = { kind = opts.overlay and "overlay" or "split" }
  assign_key(tree, pair, {})
  pair.direction, pair.size, pair.sizing = opts.split or "right", opts.size, opts.sizing
  pair.children, pair.active = { node, child }, 2
  replace(tree, path, pair)
  return tree:focus(child.key)
end

function Tree:split(target, subtree, opts)
  return wrap(self, target, prepare(self, subtree), opts or {})
end

function Tree:overlay(target, subtree)
  return wrap(self, target, prepare(self, subtree), { overlay = true })
end

local function retire(node)
  if node.kind == "window" and windows.resource(node.key) then
    windows.release(node.key)
  end
  for _, child in ipairs(node.children or {}) do
    retire(child)
  end
  if node.kind == "split" then
    windows.release_split(node.key)
  end
end

local function detach(tree, path)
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
      windows.release_split(parent.key)
    end
    replace(tree, path, items[1])
    return items[1]
  end
  if #items == 0 then
    return detach(tree, path)
  end
  local function adjust(i)
    if i and i ~= index then
      return i > index and i - 1 or i
    end
  end
  local active, history = adjust(parent.active), adjust(parent.history)
  parent.active = active or history or math.min(index, #items)
  parent.history = active and history or nil
  return items[parent.active]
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
  retire(node)
  local survivor = detach(self, path)
  if self.zoomed and not self:get(self.zoomed) then
    self.zoomed = nil
  end
  if survivor then
    return self:focus(survivor.key)
  end
  ui.redraw()
end

local function append(tree, group, child)
  table.insert(group.children, child)
  return tree:focus(child.key)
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
  local survivor = detach(self, path)
  if not self:get(target.key) then
    target = assert(survivor)
    group = nil
  end
  if group then
    return append(self, group, node)
  end
  return wrap(self, target.key, node, opts)
end

function Tree:swap(key)
  local node = self:get(key)
  assert(node and node.kind == "split", "expected split")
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
    source = opts.source or windows.current(),
    session = opts.session or windows.session(),
    split = opts.split,
    overlay = opts.overlay,
  }
  local placement = {}
  for _, rule in ipairs(tree.rules) do
    local result = rule.route(request)
    if result then
      for k, v in pairs(result) do
        placement[k] = v
      end
      break
    end
  end
  for k, v in pairs(opts) do
    placement[k] = v
  end
  if opts.split then
    placement.overlay = nil
  end
  return placement, request.source
end

function Tree:open(resource, opts)
  local placement, source = route(self, resource, opts or {})
  local name = placement.group
  local group = name and self:group(name)
  local explicit = placement.split or placement.overlay
  if group and not explicit then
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
      return self:focus(hit.key)
    end
  end
  local leaf = prepare(self, {
    kind = "window",
    resource = resource,
    title = placement.title,
    follow = placement.follow,
    projection = placement.projection,
    render = placement.render,
    min_width = placement.min_width,
    min_height = placement.min_height,
    collapse_below = placement.collapse_below,
  })
  if group and not explicit then
    return append(self, group, leaf)
  end
  local child = leaf
  if name and not explicit then
    child = { kind = "tabs", name = name, children = { leaf }, active = 1 }
    assign_key(self, child, {})
  end
  if not self.root then
    self.root = child
    return self:focus(leaf.key)
  end
  local target = (opts and opts.target)
    or (group and group.children[group.active].key)
    or placement.target
    or (source and self:get(source.group) and source.group)
    or current(self).key
  placement.split = placement.split or placement.direction
  return wrap(self, target, child, placement)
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
  while node.kind == "split" and not node.title do
    node = node.children[1]
  end
  if node.title then
    return node.title
  end
  local leaf = selected(node)
  return leaf.title or naive.resources.title(leaf.resource)
end

local function bar(tree, group)
  return ui.text(function(width)
    local items, active = group.children, group.active
    local count = math.min(#items, math.max(1, width // 10))
    local first = math.max(1, math.min(active - count // 2, #items - count + 1))
    local size = math.min(26, width // count)
    local spans = { background = "panel" }
    for i = first, first + count - 1 do
      local item = items[i]
      local padding = size >= 4 and " " or ""
      local name = naive.str.truncate(label(item):gsub("%c", " "), math.max(0, size - 2 * #padding))
      local span = ui.span(padding .. name .. padding, i == active and "tabs.active" or "tabs.inactive")
      span.on_click = function()
        if tree:get(item.key) == item then
          tree:focus(item.key)
        end
      end
      spans[#spans + 1] = span
    end
    return { spans }
  end, { key = group.key, height = 1 })
end

local function measure(node, ctx, opts)
  local plan = { node = node }
  if node.kind == "window" then
    plan.focused = ctx.focused_group == node.key
    plan.width = math.max(1, node.min_width or 1, node.collapse_below or 1)
    plan.height = math.max(1, node.min_height or 1)
  elseif node.kind == "tabs" then
    local child = measure(node.children[node.active], ctx, opts)
    plan.child, plan.focused = child, child.focused
    plan.bar = #node.children > 1 or opts.show_single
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
  return plan
end

local function draw(tree, plan, width, height)
  local node = plan.node
  if node.kind == "window" then
    return ui.windows {
      key = node.key,
      resource = node.resource,
      title = node.title,
      follow = node.follow,
      projection = node.projection,
      render = node.render,
    }
  end
  if node.kind == "tabs" then
    if plan.bar and height > 1 then
      return ui.column { bar(tree, node), draw(tree, plan.child, width, height - 1) }
    end
    return draw(tree, plan.child, width, height)
  end
  local a, b = plan.first, plan.second
  if plan.width > width or plan.height > height then
    local first = a.focused or (not b.focused and node.active == 1)
    return draw(tree, first and a or b, width, height)
  end
  local first = draw(tree, a, a.width, a.height)
  local second = draw(tree, b, b.width, b.height)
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

function Tree:render(ctx, opts)
  opts = opts or {}
  local node = self:get(self.zoomed) or self.root
  if not node then
    return ui.text("")
  end
  return draw(self, measure(node, ctx, opts), opts.width or ctx.width, opts.height or ctx.height)
end

return M
