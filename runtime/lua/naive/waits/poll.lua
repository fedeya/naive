local schedules = require("naive.schedules")
local M = {}
local task = naive.task

local function sleep(ms, hold)
  if hold then return naive.sleep(ms) end
  task.wait(function(done)
    naive.defer(ms, done, false)
    return function() naive.cancel_timer(done) end
  end)
end

---@param kind string The `on` of the waits, whose `key` is a pull request URL.
---@param seconds fun(): integer Between rounds of lookups.
---@param lookup fun(url: string): string? Return a problem if GitHub gave no answer.
---@param wanted? fun(entry: Naive.Schedule): boolean Leave out waits that cannot use an answer now.
---@param desc? string Description of the poll in `:events`.
function M.new(kind, seconds, lookup, wanted, desc)
  ---@type table<string, integer>
  local failures = {}
  local scope = naive.scope("waits.poll:" .. kind, { clear = true, role = "daemon" })
  local wake = naive.stream.new()
  local due = 0

  local function report(url, problem)
    for _, entry in ipairs(schedules.waiting(kind)) do
      if entry.wait.key == url and entry.wait.problem ~= problem then
        entry.wait.problem = problem
        schedules.save(entry.session.id, entry)
      end
    end
  end

  local function check(url)
    local problem = lookup(url)
    if not problem then
      if (failures[url] or 0) >= 3 then report(url) end
      failures[url] = nil
    else
      failures[url] = (failures[url] or 0) + 1
      if failures[url] == 3 then
        report(url, problem)
        naive.notify("Cannot check " .. url .. " · " .. problem)
      end
    end
  end

  local function enabled()
    return naive.g.schedules ~= false and naive.g.github ~= false
  end

  local function round()
    if not enabled() then return end
    local entries = schedules.waiting(kind)
    if #entries == 0 then return end
    if os.time() >= due then
      due = os.time() + seconds()
      local urls, seen = {}, {}
      for _, entry in ipairs(entries) do
        local url = entry.wait.key
        if not seen[url] and (not wanted or wanted(entry)) then
          seen[url] = true
          urls[#urls + 1] = url
        end
      end
      table.sort(urls)
      for _, url in ipairs(urls) do
        if not enabled() then return end
        check(url)
      end
      entries = schedules.waiting(kind)
      if #entries == 0 then return end
    end
    local delay = math.max(1, due - os.time())
    for _, entry in ipairs(entries) do
      if (failures[entry.wait.key] or 0) < 3 then return delay, true end
    end
    return delay, false
  end

  scope:spawn(function()
    local delay = wake:next()
    while true do
      local hold
      if not delay then delay, hold = round() end
      if delay then
        delay = task.race {
          function() return wake:next() end,
          function() sleep(delay * 1000, hold ~= false) end,
        }
      else
        delay = wake:next()
      end
    end
  end)

  local function scan() wake:emit(nil) end
  local function soon(delay)
    if not enabled() then return end
    if delay then due = os.time() + delay end
    wake:emit(math.max(1, delay or 1))
  end
  scope:watch(naive.workspace.daemon_ready, function(value)
    if value then scan() end
  end, { name = "workspace.daemon_ready", immediate = true, desc = desc })
  scope:watch(naive.workspace.active_session, function(value)
    if value then scan() end
  end, { name = "workspace.active_session", immediate = true, desc = desc })
  return { scan = scan, soon = soon }
end

return M
