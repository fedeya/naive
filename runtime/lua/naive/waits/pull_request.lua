-- Let a schedule wait until a pull request merges or closes. Any pull request
-- works, also one that no session has linked.
local api = require("naive.github.api")
local schedules = require("naive.schedules")
local M = {
  poll_seconds = 60, -- Between lookups of the pull requests that schedules wait for.
}
local kind = "pull_request"
local function number(url) return select(2, url:match(api.pull_url)) end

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
    label = "#" .. number(url) .. (merged and " merged" or " closed"),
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

local poll = require("naive.waits.poll").new(kind, function() return M.poll_seconds end, function(url, done)
  api.pull(url, function(pull, err)
    if err then return done(err) end
    if pull.state ~= "OPEN" then M.resolved(url, pull.state == "MERGED") end
    done()
  end)
end)

---What to pass as the `wait` of a schedule that runs once this pull request
---merges or closes.
---@param url string
---@return Naive.ScheduleWait
function M.wait(url)
  assert(naive.g.github ~= false, "The user has disabled GitHub checks")
  assert(type(url) == "string" and #url <= 512 and number(url),
    "Expected https://github.com/owner/repo/pull/number")
  poll.soon(0) -- It may have merged already.
  return { on = kind, key = url, name = "#" .. number(url), when = "when " .. url .. " merges or closes" }
end

-- The same group as the schedules, so that clearing it stops all of them.
local group = naive.group("schedules", { role = "daemon" })
-- Also picks up saved waits after a restart and those of a session that was paused.
group:on("session.enter", function() poll.scan() end, { desc = "Check the pull requests that schedules wait for" })
group:on("daemon.start", function() poll.scan() end, { desc = "Check the pull requests that schedules wait for" })
-- The session that owns the pull request already knows. Do not wait for a lookup.
group:on("github.merged", function(event)
  if naive.g.schedules == false then return end
  for _, url in ipairs(event.urls) do M.resolved(url, true) end
end, { desc = "Run schedules that waited for a merge" })

return M
