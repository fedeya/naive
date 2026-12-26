local schedules = require("naive.schedules")
local M = {}

---@param kind string The `on` of the waits, whose `key` is a pull request URL.
---@param seconds fun(): integer Between rounds of lookups.
---@param lookup fun(url: string, done: fun(problem?: string)) Report what happened, then call `done`. A problem means that GitHub gave no answer.
---@param wanted? fun(entry: Naive.Schedule): boolean Leave out waits that cannot use an answer now.
function M.new(kind, seconds, lookup, wanted)
  ---@type table<string, integer>
  local failures = {}
  local checked = 0
  local polling = false

  local function report(url, problem)
    for _, entry in ipairs(schedules.waiting(kind)) do
      if entry.wait.key == url and entry.wait.problem ~= problem then
        entry.wait.problem = problem
        schedules.save(entry.session.id, entry)
      end
    end
  end

  local function poll(urls)
    polling = true
    local function check(i)
      local url = urls[i]
      if not url then
        polling = false
        return
      end
      lookup(url, function(problem)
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
        check(i + 1)
      end)
    end
    check(1)
  end

  local function scan()
    if naive.g.schedules == false or naive.g.github == false then return end
    local urls, seen, waiting, hold = {}, {}, false, false
    for _, entry in ipairs(schedules.waiting(kind)) do
      local url = entry.wait.key
      waiting = true
      hold = hold or (failures[url] or 0) < 3
      if not seen[url] and (not wanted or wanted(entry)) then
        seen[url] = true
        urls[#urls + 1] = url
      end
    end
    if not waiting then return end
    table.sort(urls)
    local now = os.time()
    if not polling and now >= checked + seconds() then
      checked = now
      poll(urls)
    end
    naive.defer(math.max(1, checked + seconds() - now) * 1000, scan, hold)
  end

  ---Look now, after a delay, or when the next round is due.
  ---@param delay? integer Seconds.
  local function soon(delay)
    if delay then checked = os.time() - seconds() + delay end
    naive.defer(math.max(1, delay or 1) * 1000, scan, true)
  end
  return { scan = scan, soon = soon }
end

return M
