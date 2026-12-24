local ui = require("naive.ui")

---@param ctx Naive.Context
---@return Naive.Node
return function(ctx)
  if not ctx.session then return ui.surface(ctx.surfaces.transcript) end
  local session = ctx.session
  local window = ui.window { key = "transcript", resource = session.conversation }
  if not session.queued then return window end

  local step = session.setup_step or (session.setup_seconds and "Preparing session" or "Message queued")
  local elapsed = session.setup_seconds and (" · %ds"):format(session.setup_seconds) or ""
  local status = ui.text(function(width)
    local room = math.max(0, width - 4 - naive.str.width(elapsed))
    return { {
      ui.span("  ◌ ", "info"),
      ui.span(naive.str.truncate(step:gsub("%c", " "), room), "muted"),
      ui.span(elapsed, "muted"),
    } }
  end, { height = 1 })
  window.decorate = function(view, content)
    if not view.primary or view.height < 5 then return content end
    return ui.column { content, status }
  end
  return window
end
