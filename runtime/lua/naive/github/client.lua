local pr = require("naive.github.api").pull_url
local bridge = naive.bridge

return function(M)
  local function conflicting(session)
    local links = session.links
    if not links or not next(links) then
      return false
    end
    for url, state in pairs(links) do
      if (state == "open" or state == "linked") and url:match(pr) and M.conflicts.get(url:lower(), session.host) then
        return true
      end
    end
    return false
  end

  local organize = require("naive.sessions")
  organize.add_section({
    name = "Conflicts",
    mark = require("naive.conversation").icons.needs_input,
    match = conflicting,
  }, "Working")
  organize.add_section({ name = "In review", folded = true, match = M.tracking }, "Idle")

  function M.refresh()
    local session = naive.sessions.list({ id = naive.windows.session() })[1]
    bridge.call("github.refresh", session and session.uuid or "", function(label, reason)
      naive.notify(reason or label ~= "" and label or "No open pull requests for this branch")
    end, { host = session and session.host })
  end

  function M.refresh_link(id, url)
    local session = naive.sessions.list({ id = id })[1]
    if session then
      bridge.emit("github.refresh_link", { session = session.uuid, url = url }, { host = session.host })
    end
  end
end
