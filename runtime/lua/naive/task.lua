-- Each resume runs inside a host action. Never retain the host's borrowed
-- session or pending requests across a yield.
local M = {}
local Task = {}
Task.__index = Task
local current
local waiting = {}

local function running()
  assert(current and current.thread == coroutine.running(), "expected a suspendable action")
  return current
end

local function result(task)
  local values = task.values
  if not values[1] then error(values[2], 0) end
  return table.unpack(values, 2, values.n)
end

local function finish(task, values)
  task.values = values
  local listeners = task.listeners
  task.listeners = nil
  for done in pairs(listeners) do done(task) end
end

local function resume(task, ...)
  local parent = current
  current = task
  local values = table.pack(coroutine.resume(task.thread, ...))
  current = parent
  if coroutine.status(task.thread) == "suspended" then
    if values[2] == waiting then return end
    values = table.pack(false, "unexpected coroutine yield in action")
  end
  if not values[1] then coroutine.close(task.thread) end
  finish(task, values)
  if task.action then return result(task) end
end

local function new(fn)
  return setmetatable({ thread = coroutine.create(fn), listeners = {} }, Task)
end

function M._invoke(fn, ...)
  local task = new(fn)
  task.action = true
  return resume(task, ...)
end

-- Register one completion and an optional cancellation function. Some
-- providers can answer inline, before the caller has had a chance to yield.
function M.wait(start)
  local task = running()
  local active, registering, immediate = true, true, nil
  local function done(...)
    if not active then return end
    active = false
    if registering then
      immediate = table.pack(...)
    else
      task.stop = nil
      resume(task, ...)
    end
  end
  local ok, stop = pcall(start, done)
  registering = false
  if not ok then
    active = false
    error(stop, 0)
  end
  if immediate then return table.unpack(immediate, 1, immediate.n) end
  task.stop = function()
    active = false
    if stop then stop() end
  end
  return coroutine.yield(waiting)
end

function Task:cancel()
  if self.values then return end
  running()
  assert(coroutine.status(self.thread) == "suspended", "cannot cancel a running task")
  if self.stop then self.stop() end
  self.stop = nil
  coroutine.close(self.thread)
  finish(self, table.pack(false, "task cancelled"))
end

function Task:join()
  assert(self ~= running(), "cannot join the current task")
  if not self.values then
    M.wait(function(done)
      self.listeners[done] = true
      return function()
        if self.listeners then self.listeners[done] = nil end
      end
    end)
  end
  return result(self)
end

function M.spawn(fn)
  running()
  local task = new(fn)
  resume(task)
  return task
end

local function group(functions, race)
  running()
  local tasks, results = {}, {}
  local remaining = #functions
  assert(not race or remaining > 0, "race needs at least one task")
  for i, fn in ipairs(functions) do tasks[i] = new(fn) end
  if remaining == 0 then return end

  local winner = M.wait(function(done)
    local settled = false
    local function stop()
      settled = true
      for _, task in ipairs(tasks) do task:cancel() end
    end
    for i, task in ipairs(tasks) do
      local function complete(completed)
        if settled then return end
        remaining = remaining - 1
        results[i] = completed.values[2]
        if race or not completed.values[1] or remaining == 0 then
          stop()
          done(completed)
        end
      end
      task.listeners[complete] = true
      resume(task)
      if settled then break end
    end
    return stop
  end)
  if race or not winner.values[1] then return result(winner) end
  return table.unpack(results, 1, #tasks)
end

function M.all(functions) return group(functions, false) end
function M.race(functions) return group(functions, true) end

return M
