-- Let a schedule wait until a pull request merges or closes. Any pull request
-- works, also one that no session has linked.
local schedules = require("naive.schedules")
local M = {
  poll_seconds = 60, -- Between lookups of the pull requests that schedules wait for.
}
local kind = "pull_request"
local pattern = "^https://github%.com/[%w_.-]+/[%w_.-]+/pull/(%d+)$"

local function same(url)
  return function(entry) return entry.wait.key:lower() == url:lower() end
end

---Run the schedules that waited for this pull request. Their action receives
---`url`, `merged`, a sentence in `text` and a short `label`.
---@param url string
---@param merged boolean Whether it merged, instead of closing without that.
---@return integer count
function M.resolved(url, merged)
  return schedules.happened(kind, same(url), {
    url = url, merged = merged, text = url .. (merged and " was merged." or " was closed without merging."),
    label = "#" .. url:match(pattern) .. (merged and " merged" or " closed"),
  })
end

---Whether a session has something to do at the end of this pull request.
---Settling the session on that merge would leave it undone.
---@param session Naive.Session
---@param url string
function M.awaits(session, url)
  if naive.g.schedules == false then return false end
  for _, entry in ipairs(schedules.list(session)) do
    if entry.wait and entry.wait.on == kind and same(url)(entry) then return true end
  end
  return false
end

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

-- One lookup at a time. GitHub only says whether a pull request changed when asked.
local function poll(urls)
  polling = true
  local function check(i)
    local url = urls[i]
    if not url then
      polling = false
      return
    end
    naive.system({ "gh", "pr", "view", url, "--json", "state", "--jq", ".state" }, {
      cwd = "/", timeout = 15000, env = { GH_PROMPT_DISABLED = "1" },
    }, function(result)
      local state = not result.error and result.code == 0 and result.stdout:match("%u+")
      if state then
        if (failures[url] or 0) >= 3 then report(url) end
        failures[url] = nil
        if state ~= "OPEN" then M.resolved(url, state == "MERGED") end
      else
        failures[url] = (failures[url] or 0) + 1
        if failures[url] == 3 then
          local reason = result.error or (result.stderr or ""):match("[^\r\n]+") or "PR lookup failed"
          report(url, reason)
          naive.notify("Cannot check " .. url .. " · " .. reason)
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
  local urls, seen, hold = {}, {}, false
  for _, entry in ipairs(schedules.waiting(kind)) do
    local url = entry.wait.key
    if not seen[url] then
      seen[url] = true
      urls[#urls + 1] = url
      -- A pull request that cannot be read must not keep the workspace up forever.
      hold = hold or (failures[url] or 0) < 3
    end
  end
  if #urls == 0 then return end
  table.sort(urls)
  local now = os.time()
  if not polling and now >= checked + M.poll_seconds then
    checked = now
    poll(urls)
  end
  naive.defer(math.max(1, checked + M.poll_seconds - now) * 1000, scan, hold)
end

---What to pass as the `wait` of a schedule that runs once this pull request
---merges or closes.
---@param url string
---@return Naive.ScheduleWait
function M.wait(url)
  assert(naive.g.github ~= false, "The user has disabled GitHub checks")
  assert(type(url) == "string" and #url <= 512 and url:match(pattern),
    "Expected https://github.com/owner/repo/pull/number")
  checked = 0 -- Look it up now. It may have merged already.
  naive.defer(1000, scan, true)
  return { on = kind, key = url, name = "#" .. url:match(pattern), when = "when " .. url .. " merges or closes" }
end

-- The same group as the schedules, so that clearing it stops all of them.
local group = naive.group("schedules")
-- Also picks up saved waits after a restart and those of a session that was paused.
group:on("session.enter", function() scan() end, { desc = "Check the pull requests that schedules wait for" })
-- The session that owns the pull request already knows. Do not wait for a lookup.
group:on("github.merged", function(event)
  if naive.g.schedules == false then return end
  for _, url in ipairs(event.urls) do M.resolved(url, true) end
end, { desc = "Run schedules that waited for a merge" })

return M
