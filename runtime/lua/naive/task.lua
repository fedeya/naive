local M = {}
local events = require("naive.events")
local cancelled = setmetatable({}, { __tostring = function() return "task cancelled" end })
function M.is_cancelled(err) return err == cancelled end
local Task = {}
Task.__index = Task
local current
local waiting = {}

local function running()
  assert(current and current.thread == coroutine.running(), "expected a suspendable action")
  return current
end

local function result(task)
  task.observed = true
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
    if values[2] == waiting then
      if task.cancel_requested then task:cancel() end
      return
    end
    values = table.pack(false, "unexpected coroutine yield in action")
  end
  if not values[1] then coroutine.close(task.thread) end
  finish(task, values)
  if task.action then return result(task) end
  if not values[1] and not task.observed and not M.is_cancelled(values[2]) then
    naive.defer(0, function()
      if not task.observed then error(values[2], 0) end
    end, true)
  end
end

local function new(fn)
  return setmetatable({ thread = coroutine.create(fn), listeners = {} }, Task)
end

function M._invoke(fn, ...)
  local task = new(fn)
  task.action = true
  return resume(task, ...)
end

function M._sync(fn, ...)
  if not current or current.thread ~= coroutine.running() then return pcall(fn, ...) end
  local previous = current.synchronous
  current.synchronous = true
  local values = table.pack(pcall(fn, ...))
  current.synchronous = previous
  return table.unpack(values, 1, values.n)
end

function M.wait(start)
  local task = running()
  assert(not task.synchronous, "use scope:spawn to wait inside a reactive callback")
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
  events.outside_render("task cancellation")
  assert(coroutine.status(self.thread) == "suspended", "cannot cancel a running task")
  local stop = self.stop
  self.stop = nil
  local ok, err = true, nil
  if stop then ok, err = pcall(stop) end
  local closed, reason = coroutine.close(self.thread)
  finish(self, table.pack(false, cancelled))
  if not ok then error(err, 0) end
  if not closed then error(reason, 0) end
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

function M._managed(scope, fn)
  local task = new(fn)
  task.scope = scope
  local release = scope:defer(function()
    if task.values then return end
    if coroutine.status(task.thread) == "suspended" then task:cancel()
    else task.cancel_requested = true end
  end)
  task.listeners[release] = true
  resume(task)
  return task
end

function M.spawn(fn)
  events.outside_render("task.spawn")
  if current and current.scope and current.thread == coroutine.running() then
    return current.scope:spawn(fn)
  end
  local task = new(fn)
  resume(task)
  return task
end

local function group(functions, race)
  running()
  local tasks, results = {}, {}
  local remaining = #functions
  assert(not race or remaining > 0, "race needs at least one task")
  for i, fn in ipairs(functions) do
    tasks[i] = new(fn)
    tasks[i].scope = current.scope
  end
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
        completed.observed = true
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

function M.timeout(ms, fn)
  return M.race({ fn, function()
    naive.sleep(ms)
    error("task timed out", 0)
  end })
end

function M.retry(opts, fn)
  local times = opts.times or 3
  assert(math.type(times) == "integer" and times > 0, "expected a positive attempt count")
  for attempt = 1, times do
    local values = table.pack(pcall(fn, attempt))
    if values[1] then return table.unpack(values, 2, values.n) end
    local err = values[2]
    if M.is_cancelled(err) or attempt == times or opts.when and not opts.when(err) then error(err, 0) end
    local delay = opts.delay or 0
    if type(delay) == "function" then delay = delay(attempt, err) end
    if delay > 0 then naive.sleep(delay) end
  end
end

function M.every(ms, fn)
  running()
  while true do
    local delay = fn()
    if delay == nil then delay = type(ms) == "function" and ms() or ms end
    naive.sleep(delay)
  end
end

return M
