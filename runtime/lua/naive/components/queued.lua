local ui = require("naive.ui")

---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  local session = ctx.session
  if not session or not session.queued or ctx.height < 5 then return end
  if require("naive.checkouts").pending(session) then return end
  local step = session.setup_step or (session.setup_seconds and "Preparing session" or "Message queued")
  local elapsed = session.setup_seconds and (" · %ds"):format(session.setup_seconds) or ""
  return ui.text(function(width)
    local room = math.max(0, width - 4 - naive.str.width(elapsed))
    return { {
      ui.span("  ◌ ", "info"),
      ui.span(naive.str.truncate(step:gsub("%c", " "), room), "muted"),
      ui.span(elapsed, "muted"),
    } }
  end, { height = 1, dim_with = ctx.window and ctx.window:key("naive.history") })
end
