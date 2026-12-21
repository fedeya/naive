local ui = require("naive.ui")

---@type table<Naive.Status, Naive.Style>
local colors = {
  error = "warning", needs_input = "warning",
  loading = "info", sending = "info", working = "info",
  done = "accent",
}

---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  local id = ctx.active
  if not id then return nil end
  local session = ctx.session
  ---@cast session Naive.ActiveSession
  local name = session.provider ~= "" and session.provider or "Agent"
  local status = session.status
  -- Show what the next prompt will use, since permissions matter most.
  local label = { (name:gsub("^%l", string.upper)) }
  for _, option in ipairs(session.options) do label[#label + 1] = option.label end
  return ui.input {
    key = "composer",
    buffer = ctx.draft,
    title = "Prompt",
    placeholder = "Write a message…",
    vim = true,
    height = 3,
    max_rows = math.max(1, math.min(6, ctx.height // 4)),
    border = true,
    label = table.concat(label, " · "),
    badge = ui.span("· " .. status:gsub("_", " "), colors[status] or "muted"),
    on_submit = function() naive.sessions.submit(id) end,
  }
end
