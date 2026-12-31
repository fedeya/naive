local ui = require("naive.ui")
local organize = require("naive.sessions")
local rows = require("naive.session_rows")

---@param sessions Naive.Session[]
---@return boolean several
---@return table<string, boolean> dupes
local function project_context(sessions)
  local first, several = organize.located(sessions[1]), false
  local seen, dupes = {}, {}
  for _, session in ipairs(sessions) do
    local key, label = organize.located(session)
    if key ~= first then several = true end
    if seen[label] and seen[label] ~= key then
      dupes[label] = true
    else
      seen[label] = key
    end
  end
  return several, dupes
end

---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  local plan = organize.arranged(ctx)
  local settled = plan.settled
  if #settled == 0 then return end
  local several, dupes = project_context(ctx.sessions)
  local section = organize.settled
  local folded = organize.folded(section)
  local list = { filter = plan.filter, rows.heading("section", section, ui.span(section.name, "muted"), #settled) }
  local labels = several and not plan.filter and dupes or nil
  local height = 1
  for _, session in ipairs(settled) do
    if session.active or not folded then
      local right
      if several and plan.filter then
        local _, label = organize.group(session)
        right = { rows.project_tag(session, dupes[label]) }
      end
      local row = rows.session(session, { sessions = ctx.sessions, project_labels = labels, right = right })
      if not row.subtitle then row.min_text = 14 end
      height = height + (row.subtitle and 2 or 1)
      list[#list + 1] = row
    end
  end
  return (rows.mount(ctx, "settled", list, {
    title = "Settled", height = math.min(height, math.max(1, ctx.height // 3)),
  }))
end
