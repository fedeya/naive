local events = require("naive.events")
local M, Hook = {}, {}
Hook.__index = Hook

function M.new(opts)
  return setmetatable({ listeners = {}, name = opts and opts.name }, Hook)
end

function M._callable(name, fn)
  return setmetatable(M.new { name = name }, {
    __index = Hook,
    __call = function(_, value)
      return fn(value)
    end,
  })
end

Hook.add = events.subscribe

function Hook:has()
  return #self.listeners > 0
end

function Hook:run(event)
  assert(type(event) == "table", "expected an event table")
  for _, entry in ipairs { table.unpack(self.listeners) } do
    if event.cancelled then
      break
    end
    entry.call(event)
  end
  return event
end

return M
