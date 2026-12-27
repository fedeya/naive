local ui = require("naive.ui")
local organize = require("naive.sessions")
local projects = require("naive.projects")
local rows = require("naive.session_rows")

---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  local settled = organize.sidebar_outline(ctx).settled
  if #settled == 0 then return end
  local first, several = organize.located(ctx.sessions[1]), false
  for _, session in ipairs(ctx.sessions) do
    if organize.located(session) ~= first then several = true break end
  end
  local section = organize.settled
  local folded = organize.folded(section)
  local list = { rows.heading("section", section, ui.span(section.name, "muted"), #settled) }
  for _, session in ipairs(settled) do
    if session.active or not folded then
      local _, label = organize.group(session)
      list[#list + 1] = rows.session(session, {
        right = several and { ui.span(projects.on(label, session.host), "sidebar.detail") } or nil, sessions = ctx.sessions,
      })
    end
  end
  return (rows.mount(ctx, "settled", list, {
    title = "Settled", height = math.min(#list, math.max(1, ctx.height // 3)),
  }))
end
