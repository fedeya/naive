local api = require("naive.github.api")
local pr = api.pull_url
local M = {}
---@type Naive.Topic<Naive.MergeEvent>
M.merged = api.merged
---@type Naive.Topic<{session_id: Naive.SessionId, url: string}>
M.linked = naive.stream.new({ name = "github.linked", deferred = true })

local scope = naive.scope("github.bridge", { clear = true })
M.conflicts = naive.bridge.shared("github.conflicts", function() naive.ui.redraw() end)
scope:defer(M.conflicts.dispose)

---@param session Naive.Session
function M.pull_requests(session)
  local links = session.links
  if not links or not next(links) then return {} end
  local entries = {}
  for url, state in pairs(links) do
    local _, number = url:match(pr)
    if number and state ~= "unlinked" then
      local conflicting = state == "open" and M.conflicts.get(url:lower(), session.host) or nil
      entries[#entries + 1] = {
        url = url, number = number, state = state,
        label = "#" .. number .. " " .. (conflicting and "conflicts" or state), conflicting = conflicting,
      }
    end
  end
  if #entries > 1 then
    table.sort(entries, function(a, b)
      if a.label == b.label then return a.url < b.url end
      return a.label < b.label
    end)
  end
  return entries
end

function M.label(session)
  local labels = {}
  for i, entry in ipairs(M.pull_requests(session)) do labels[i] = entry.label end
  return table.concat(labels, " · ")
end

---Whether a session has linked PRs that can still change.
---@param session Naive.Session
---@return boolean
function M.tracking(session)
  local links = session.links
  if not links or not next(links) then return false end
  for url, state in pairs(links) do
    if (state == "open" or state == "linked") and url:match(pr) then return true end
  end
  return false
end

naive.on_client(function() require("naive.github.client")(M) end)
naive.on_daemon(function() require("naive.github.daemon")(M) end)
return M
