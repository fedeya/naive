return function(lent)
local outside = require("naive.events").outside_render
local tasks = require("naive.task")
local M = {}
local Value, Atom = {}, {}
Value.__index = Value
Atom.__index = Atom
setmetatable(Atom, Value)

local function equal(a, b)
  return a == b
end
function M.shallow_equal(a, b)
  if a == b then
    return true
  end
  if type(a) ~= "table" or type(b) ~= "table" then
    return false
  end
  for k, v in pairs(a) do
    if b[k] ~= v then
      return false
    end
  end
  for k in pairs(b) do
    if a[k] == nil then
      return false
    end
  end
  return true
end

local function node(opts)
  return { version = 0, users = setmetatable({}, { __mode = "k" }), equals = opts and opts.equals or equal }
end

function M.atom(initial, opts)
  local a = node(opts)
  a.value = initial
  return setmetatable(a, Atom)
end

function M.computed(fn, opts)
  local c = node(opts)
  c.read = fn
  return setmetatable(c, Value)
end

local tracking = setmetatable({}, { __mode = "k" })
local function collect(deps, fn, ...)
  local thread = coroutine.running()
  local saved = tracking[thread]
  tracking[thread] = deps
  local ok, result = tasks._sync(fn, ...)
  tracking[thread] = saved
  if not ok then
    error(result, 0)
  end
  return result
end

local function link(observer, deps)
  for dep in pairs(observer.deps or {}) do
    dep.users[observer] = nil
  end
  observer.deps = deps
  for dep in pairs(deps) do
    dep.users[observer] = true
  end
end

local refresh
local function changed(observer)
  if not observer.deps then
    return true
  end
  for dep, version in pairs(observer.deps) do
    refresh(dep)
    if version ~= dep.version then
      return true
    end
  end
  return false
end

local function evaluate(c)
  if c.failed or changed(c) then
    local deps = {}
    local ok, value = pcall(collect, deps, c.read)
    link(c, deps)
    if not ok then
      error(value, 0)
    end
    if c.version == 0 or not c.equals(c.value, value) then
      c.version = c.version + 1
      c.value = value
    end
  end
  c.dirty = false
end

function refresh(c)
  if not c.read or c.deps and not c.dirty and not c.failed then
    return
  end
  assert(not c.evaluating, "reactive dependency cycle")
  c.evaluating = true
  local ok, err = pcall(evaluate, c)
  c.evaluating = false
  if not ok then
    c.failed = true
    error(err, 0)
  end
  c.failed = false
end

local function is_tracking()
  return tracking[coroutine.running()] ~= nil
end

function Value:get()
  refresh(self)
  local deps = tracking[coroutine.running()]
  if deps then
    deps[self] = self.version
  end
  return self.value
end

local pending, effects, depth = {}, {}, 0
local screen = { deps = {} }
local function invalidate(source)
  for observer in pairs(source.users) do
    if observer.read then
      if not observer.dirty or observer.failed then
        observer.dirty = true
        invalidate(observer)
      end
    else
      pending[observer] = true
    end
  end
end

local function cleanup(observer)
  local fn = observer.cleanup
  observer.cleanup = nil
  if fn then
    collect(nil, fn)
  end
end

local function run(observer)
  if not changed(observer) then
    return
  end
  if observer == screen then
    for dep in pairs(screen.deps) do
      refresh(dep)
      screen.deps[dep] = dep.version
    end
    naive.ui.redraw()
    return
  end
  cleanup(observer)
  local deps = {}
  local result = collect(deps, observer.fn)
  if type(result) == "function" then
    observer.cleanup = result
  end
  if not effects[observer] then
    return cleanup(observer)
  end
  link(observer, deps)
  if changed(observer) then
    pending[observer] = true
  end
end

local function flush()
  if depth > 0 then
    return
  end
  depth = 1
  local failure, counts = nil, {}
  while next(pending) do
    local observer = assert((next(pending)))
    pending[observer] = nil
    counts[observer] = (counts[observer] or 0) + 1
    if counts[observer] > 100 then
      failure = "reactive effect cycle"
      pending = {}
      break
    end
    local ok, err = pcall(run, observer)
    if not ok then
      failure = failure or err
    end
  end
  depth = 0
  if failure then
    error(failure, 0)
  end
end

function M.batch(fn)
  outside("state.batch")
  depth = depth + 1
  local values = table.pack(tasks._sync(fn))
  depth = depth - 1
  flush()
  if not values[1] then
    error(values[2], 0)
  end
  return table.unpack(values, 2, values.n)
end

local function write(self, value)
  outside("atom:set")
  if self.equals(self.value, value) then
    return
  end
  self.value, self.version = value, self.version + 1
  invalidate(self)
  return true
end

function Atom:set(value)
  if write(self, value) then
    flush()
  end
end

local function publish(atom, value)
  if write(atom, value) and next(pending) and depth == 0 then
    naive.defer(0, flush, true)
  end
end

function Atom:update(fn)
  outside("atom:update")
  self:set(fn(self.value))
end

function M.effect(fn)
  outside("state.effect")
  local observer = { fn = fn }
  effects[observer] = true
  local function stop()
    outside("stopping an effect")
    effects[observer], pending[observer] = nil, nil
    link(observer, {})
    cleanup(observer)
  end
  local ok, err = pcall(M.batch, function()
    run(observer)
  end)
  if not ok then
    stop()
    error(err, 0)
  end
  return stop
end

function M.watch(source, fn, opts)
  local read = type(source) == "function" and source or function()
    return source:get()
  end
  local equals = opts and opts.equals or equal
  local previous, initialized
  return M.effect(function()
    local value = read()
    if initialized and equals(previous, value) then
      return
    end
    local notify, old = initialized or opts and opts.immediate, previous
    previous, initialized = value, true
    if notify then
      collect(nil, fn, value, old)
    end
  end)
end

local demands, staged = {}, nil
local frame
local function render_tracked(load, root, render, ...)
  local saved = frame
  local requests, deps = {}, {}
  frame = requests
  local ok, result = pcall(collect, deps, render, ...)
  frame = saved
  if not ok then
    error(result, 0)
  end
  load(function()
    if root then
      link(screen, {})
      staged = {}
    end
    for dep, version in pairs(deps) do
      screen.deps[dep], dep.users[screen] = version, true
    end
    for request, value in pairs(requests) do
      staged[request] = value
    end
  end)
  return result
end

local function finish_demands()
  if not staged then
    return
  end
  local previous = demands
  demands, staged = staged, nil
  for request in pairs(previous) do
    if demands[request] == nil then
      request("target", nil)
    end
  end
  for request, value in pairs(demands) do
    request("target", value)
  end
end

local function demand(opts)
  local target = M.atom(nil, opts)
  local request, queued = naive.ui.loader(function(_, value)
    target:set(value)
  end)
  local function emit_demand(key, value)
    if queued(key) or not target.equals(target.value, value) then
      request(key, value)
    end
  end
  return target,
    function(value)
      if frame then
        frame[emit_demand] = value
      else
        emit_demand("target", value)
      end
    end
end
lent.state = {
  tracking = is_tracking,
  publish = publish,
  render = render_tracked,
  finish_demands = finish_demands,
  demand = demand,
}
return M
end
