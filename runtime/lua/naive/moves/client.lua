-- Show moves in the conversation and tell when a session followed its agent.
local ui = require("naive.ui")

naive.group("moves", { role = "client" }):on("session.moved", function(event)
  if event.followed then
    local cwd = event.session.cwd
    -- Notices are short. The status line has the whole path.
    local title = not event.session.active and event.session.title
    naive.notify("Moved to " .. (cwd:match("([^/]+)/?$") or cwd) .. (title and " · " .. title or ""))
  end
end, { desc = "Tell when a session follows its agent" })

naive.transcript.origins["naive.move"] = function(item, view)
  local data = item.data.origin.data
  local label = data.failed and "Could not move to a worktree  " or "Moved to  "
  local room = view.width - 2 * naive.transcript.gutter - naive.str.width(label) - 4
  local detail = data.failed or data.cwd
  return {
    ui.fold {
      key = "move",
      summary = {
        ui.span("↳ ", data.failed and "warning" or "info"),
        ui.span(label, "muted"),
        ui.span(naive.str.truncate(detail, math.max(0, room), not data.failed and "start" or nil), "text"),
      },
      children = { ui.text(view.text(), { key = "text", guide = "muted" }) },
    },
  }
end
