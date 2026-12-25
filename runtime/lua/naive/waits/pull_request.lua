-- Hold a scheduled prompt until a pull request merges or closes. Any pull
-- request works, also one that no session has linked.
local schedules = require("naive.schedules")
local M = {
  poll_seconds = 60, -- Between lookups of the pull requests that sessions wait for.
}
local name = "pull_request"
local pattern = "^https://github%.com/[%w_.-]+/[%w_.-]+/pull/(%d+)$"

---Run the prompts that waited for this pull request.
---@param url string
---@param merged boolean Whether it merged, instead of closing without that.
---@return integer count
function M.resolved(url, merged)
  return schedules.happened(name, function(item) return item.key:lower() == url:lower() end,
    url .. (merged and " was merged." or " was closed without merging."),
    "#" .. url:match(pattern) .. (merged and " merged" or " closed"))
end

---Whether a session has a prompt for the end of this pull request. Settling the
---session on that merge would leave the prompt unsent.
---@param session Naive.Session
---@param url string
function M.awaits(session, url)
  if naive.g.schedules == false then return false end
  for _, item in ipairs(schedules.list(session)) do
    if item.on == name and item.key:lower() == url:lower() then return true end
  end
  return false
end

-- Lookups that keep failing, by URL. The user may have removed the pull
-- request or signed out of GitHub.
---@type table<string, {count: integer, reason: string}>
local problems = {}
local checked = 0 -- When the last round of lookups started.
local polling = false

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
        problems[url] = nil
        if state ~= "OPEN" then M.resolved(url, state == "MERGED") end
      else
        local problem = problems[url] or { count = 0 }
        problem.count = problem.count + 1
        problem.reason = result.error or (result.stderr or ""):match("[^\r\n]+") or "PR lookup failed"
        problems[url] = problem
        if problem.count == 3 then naive.notify("Cannot check " .. url .. " · " .. problem.reason) end
      end
      check(i + 1)
    end)
  end
  check(1)
end

schedules.triggers[name] = {
  argument = "Run once when this pull request merges or closes. Full https://github.com/owner/repo/pull/number URL.",
  start = function(_, url)
    assert(naive.g.github ~= false, "The user has disabled GitHub checks")
    assert(type(url) == "string" and #url <= 512 and url:match(pattern),
      "Expected https://github.com/owner/repo/pull/number")
    checked = 0 -- Look it up now. It may have merged already.
    return { key = url, name = "#" .. url:match(pattern) }
  end,
  describe = function(item, ids) return "when " .. (ids and item.key or item.name) .. " merges or closes" end,
  problem = function(item) return problems[item.key] and problems[item.key].reason end,
  watch = function(waits, now)
    if naive.g.github == false then return end
    local urls, seen, hold = {}, {}, false
    for _, item in ipairs(waits) do
      if not seen[item.key] then
        seen[item.key] = true
        urls[#urls + 1] = item.key
        -- A pull request that cannot be read must not keep the workspace up forever.
        hold = hold or (problems[item.key] and problems[item.key].count or 0) < 3
      end
    end
    table.sort(urls)
    if not polling and now >= checked + M.poll_seconds then
      checked = now
      poll(urls)
    end
    return checked + M.poll_seconds - now, hold
  end,
}

-- The session that owns the pull request already knows. Do not wait for a lookup.
naive.group("schedules"):on("github.merged", function(event)
  if naive.g.schedules == false then return end
  for _, url in ipairs(event.urls) do M.resolved(url, true) end
end, { desc = "Run prompts that waited for a merge" })

return M
