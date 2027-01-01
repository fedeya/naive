return function(lent)
local events = require("naive.events")
local outside = events.outside_render
local tasks = require("naive.task")
local Scope = {}
Scope.__index = Scope

local function noop() end

local function own(scope, cleanup)
  outside("scope registration")
  if scope.muted then
    return noop
  end
  if scope.closed then
    cleanup()
    return noop
  end
  local entry = { previous = scope.last }
  if scope.last then
    scope.last.next = entry
  end
  scope.last = entry
  function entry.stop()
    outside("scope cleanup")
    if not cleanup then
      return
    end
    if entry.next then
      entry.next.previous = entry.previous
    else
      scope.last = entry.previous
    end
    if entry.previous then
      entry.previous.next = entry.next
    end
    entry.previous, entry.next = nil, nil
    local fn = cleanup
    cleanup = nil
    fn()
  end
  return entry.stop
end

function Scope:defer(fn)
  return own(self, fn)
end

function Scope:close()
  outside("scope:close")
  if self.closed then
    return
  end
  self.closed = true
  local failure
  while self.last do
    local ok, err = pcall(self.last.stop)
    if not ok then
      failure = failure or err
    end
  end
  if failure then
    error(failure, 0)
  end
end

Scope.clear = Scope.close
Scope.__close = Scope.close

local named = {}

local function new(name, opts)
  outside("scope creation")
  assert(name == nil or type(name) == "string" and name ~= "", "expected a scope name")
  local role = opts and opts.role
  assert(role == nil or role == "daemon" or role == "client", "expected daemon or client")
  local startup = lent.startup
  if name and startup then
    local cleared = startup.scopes[name]
    if startup.user_counts then
      if cleared and (cleared.all or cleared[role]) then
        return setmetatable({ name = name, role = role, closed = true }, Scope)
      end
    elseif opts and opts.clear then
      cleared = cleared or {}
      cleared[role or "all"] = true
      startup.scopes[name] = cleared
    end
  end
  if name and opts and opts.clear then
    local closing = {}
    for scope in pairs(named) do
      if scope.name == name and (not role or scope.role == role) then
        closing[#closing + 1] = scope
      end
    end
    for _, scope in ipairs(closing) do
      scope:close()
    end
  end
  local muted = role ~= nil and naive.role ~= "combined" and role ~= naive.role
  local scope = setmetatable({ name = name, role = role, muted = muted, closed = false }, Scope)
  if name and not muted then
    named[scope] = true
    scope:defer(function()
      named[scope] = nil
    end)
  end
  return scope
end

function Scope:child()
  local child = new()
  child.name, child.muted = self.name, self.muted
  local remove = own(self, function()
    child:close()
  end)
  child:defer(remove)
  return child
end

function Scope:spawn(fn)
  outside("scope:spawn")
  if self.closed or self.muted then
    return
  end
  return tasks._managed(self, fn)
end

function Scope:on(target, fn, opts)
  outside("scope:on")
  if self.closed or self.muted then
    return noop
  end
  if target.add then
    return self:hook(target, fn, opts)
  end
  return own(self, target:on(fn, opts, self.name))
end

function Scope:hook(target, fn, opts)
  outside("scope:hook")
  if self.closed or self.muted then
    return noop
  end
  return own(self, target:add(fn, opts, self.name))
end

function Scope:effect(fn)
  outside("scope:effect")
  if self.closed or self.muted then
    return noop
  end
  return own(self, naive.state.effect(fn))
end

function Scope:watch(source, fn, opts)
  outside("scope:watch")
  if self.closed or self.muted then
    return noop
  end
  local stop = naive.state.watch(source, fn, opts)
  if opts and opts.desc then
    events.describe(stop, opts.name or "Watch", opts, self.name)
  end
  return own(self, function()
    events.remove(stop)
    stop()
  end)
end

function Scope:latest(source, fn, opts)
  local child = self:child()
  local active
  local function start(value, previous)
    if active then
      active:close()
    end
    active = child:child()
    active:spawn(function()
      fn(value, previous)
    end)
  end
  if type(source) == "table" and source.on then
    child:on(source, start)
  else
    child:watch(source, start, opts)
  end
  return function()
    child:close()
  end
end

return new
end
