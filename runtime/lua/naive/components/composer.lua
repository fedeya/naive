local ui = require("naive.ui")

local colors = {
  error = "warning", needs_input = "warning",
  loading = "info", sending = "info", working = "info",
  done = "accent",
}

return function(ctx)
  local id = ctx.active
  if not id then return nil end
  local session = ctx.session
  local name = session.provider ~= "" and session.provider or "Agent"
  local status = session.status
  return ui.input {
    key = "composer",
    buffer = ctx.draft,
    title = "Prompt",
    placeholder = "Write a message…",
    height = 3,
    border = true,
    label = name:gsub("^%l", string.upper),
    badge = ui.span("· " .. status:gsub("_", " "), colors[status] or "muted"),
    hint = not ctx.following and (naive.keymap.hint("transcript.follow") or "End") .. " follow" or nil,
    submit_label = "send",
    on_submit = function() naive.sessions.submit(id) end,
  }
end
