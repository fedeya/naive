local events = require("naive.events")
local outside = events.outside_render
local M, Stream = {}, {}
Stream.__index = Stream

function M.new(opts)
  return setmetatable({ listeners = {}, name = opts and opts.name, deferred = opts and opts.deferred }, Stream)
end

Stream.on = events.subscribe

function Stream:emit(value)
  outside("stream:emit")
  assert(self.listeners, "cannot emit on a derived stream")
  for _, entry in ipairs { table.unpack(self.listeners) } do
    if not self.deferred then
      entry.call(value)
    elseif entry.callback and not entry.queued then
      if entry.once then
        entry.queued = true
      end
      naive.defer(0, function()
        entry.call(value)
      end, true)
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
    name = self.name,
    subscribe = function(fn)
      return events._connect(self, function(value)
        if predicate(value) then
          fn(value)
        end
      end)
    end,
  }, Stream)
end

function Stream:debounce(ms)
  return setmetatable({
    name = self.name,
    subscribe = function(fn)
      local timer
      local stop = events._connect(self, function(value)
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
