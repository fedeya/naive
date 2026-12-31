local events = require("naive.events")
local M, Hook = {}, {}
Hook.__index = Hook

function M.new(opts)
  return setmetatable({ listeners = {}, name = opts and opts.name, reverse = opts and opts.reverse or nil }, Hook)
end

function M.callable(name, fn, opts)
  return setmetatable(M.new { name = name, reverse = opts and opts.reverse or nil }, {
    __index = Hook,
    __call = function(_, ...)
      return fn(...)
    end,
  })
end

Hook.add = events.subscribe

function Hook:has()
  return #self.listeners > 0
end

function Hook:run(event)
  assert(type(event) == "table", "expected an event table")
  local snapshot = { table.unpack(self.listeners) }
  local first, last, step = 1, #snapshot, 1
  if self.reverse then
    first, last, step = #snapshot, 1, -1
  end
  for i = first, last, step do
    if event.cancelled then
      break
    end
    snapshot[i].call(event)
  end
  return event
end

return M
