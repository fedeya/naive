return function(resources)
  local function session_resource(field)
    return function(uri)
      for _, session in ipairs(naive.sessions.list()) do
        local resource = session[field]
        if resource and resource.uri == uri then return resource end
      end
    end
  end

  local function surface(win)
    return naive.ui.surface(win.id)
  end

  resources.register("conversation", {
    open = session_resource("conversation"),
    title = "Agent",
    render = function(win)
      for _, session in ipairs(win.context.sessions) do
        if session.conversation == win.resource and session.ready then
          return require("naive.history")({
            window = win, session = session, sessions = win.context.sessions,
          }, { footer = naive.transcript.footer })
        end
      end
      win.view = nil
      return surface(win)
    end,
  })

  resources.register("draft", {
    open = session_resource("draft_resource"),
    title = "Draft",
  })

  resources.register("terminal", {
    open = function(uri)
      for _, terminal in ipairs(naive.terminals.list()) do
        if terminal.resource.uri == uri then return terminal.resource end
      end
    end,
    title = function(resource)
      local title = naive.terminals.title(resource)
      return title and title ~= "" and title or "shell"
    end,
    render = surface,
  })
end
