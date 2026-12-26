-- Ask GitHub about the pull requests that schedules wait for. It only says
-- whether something changed when asked.
local schedules = require("naive.schedules")
local M = {}

---@param kind string The `on` of the waits, whose `key` is a pull request URL.
---@param seconds fun(): integer Between rounds of lookups.
---@param lookup fun(url: string, done: fun(problem?: string)) Report what happened, then call `done`. A problem means that GitHub gave no answer.
---@param wanted? fun(entry: Naive.Schedule): boolean Leave out waits that cannot use an answer now.
function M.new(kind, seconds, lookup, wanted)
  -- Lookups that failed in a row, by URL. The user may have removed the pull
  -- request or signed out of GitHub.
  ---@type table<string, integer>
  local failures = {}
  local checked = 0 -- When the last round of lookups started.
  local polling = false

  -- Say why a wait is stuck where the agent and the user list it.
  local function report(url, problem)
    for _, entry in ipairs(schedules.waiting(kind)) do
      if entry.wait.key == url and entry.wait.problem ~= problem then
        entry.wait.problem = problem
        schedules.save(entry.session.id, entry)
      end
    end
  end

  -- One lookup at a time.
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

  -- Ask again while a session that is not paused waits.
  local function scan()
    if naive.g.schedules == false or naive.g.github == false then return end
    local urls, seen, waiting, hold = {}, {}, false, false
    for _, entry in ipairs(schedules.waiting(kind)) do
      local url = entry.wait.key
      waiting = true
      -- A pull request that cannot be read must not keep the workspace up forever.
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
