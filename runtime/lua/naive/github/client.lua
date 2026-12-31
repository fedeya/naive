local bridge = naive.bridge

return function(M)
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
