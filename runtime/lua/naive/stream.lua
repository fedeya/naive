local outside = require("naive.events").outside_render
local M, Stream = {}, {}
Stream.__index = Stream

function M.new()
  return setmetatable({ listeners = {} }, Stream)
end

function Stream:on(fn)
  outside("stream:on")
  if self.subscribe then
    return self.subscribe(fn)
  end
  local entry = { fn = fn }
  table.insert(self.listeners, entry)
  return function()
    outside("removing a stream listener")
    entry.fn = nil
    for i, item in ipairs(self.listeners) do
      if item == entry then
        table.remove(self.listeners, i)
        break
      end
    end
  end
end

function Stream:emit(value)
  outside("stream:emit")
  assert(self.listeners, "cannot emit on a derived stream")
  for _, entry in ipairs { table.unpack(self.listeners) } do
    if entry.fn then
      entry.fn(value)
    end
  end
end

function Stream:next(predicate)
  return naive.task.wait(function(done)
    local stop
    stop = self:on(function(value)
      if not predicate or predicate(value) then
        stop()
        done(value)
      end
    end)
    return stop
  end)
end

function Stream:filter(predicate)
  return setmetatable({
    subscribe = function(fn)
      return self:on(function(value)
        if predicate(value) then
          fn(value)
        end
      end)
    end,
  }, Stream)
end

function Stream:debounce(ms)
  return setmetatable({
    subscribe = function(fn)
      local timer
      local stop = self:on(function(value)
        if timer then
          naive.cancel_timer(timer)
        end
        local function fire()
          if timer ~= fire then
            return
          end
          timer = nil
          fn(value)
        end
        timer = fire
        naive.defer(ms, fire)
      end)
      return function()
        stop()
        if timer then
          naive.cancel_timer(timer)
          timer = nil
        end
      end
    end,
  }, Stream)
end

return M
