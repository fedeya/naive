local ui = require("naive.ui")
local conversation = require("naive.conversation")
local organize = require("naive.sessions")
local projects = require("naive.projects")
local rows = require("naive.session_rows")

---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  local settled = organize.sidebar_outline(ctx).settled
  if #settled == 0 then return end
  local section = organize.settled
  local folded = organize.folded(section)
  local items = { { id = "section", kind = "section" } }
  for _, session in ipairs(settled) do
    if session.active or not folded then items[#items + 1] = session end
  end
  local first, several = organize.located(ctx.sessions[1]), false
  for _, session in ipairs(ctx.sessions) do
    if organize.located(session) ~= first then several = true break end
  end
  return ui.list {
    key = "settled",
    title = "Settled",
    height = math.min(#items, math.max(1, ctx.height // 3)),
    items = items,
    active = ctx.active,
    follow_active = true,
    render = function(item, state)
      if item.kind then
        return rows.heading(section, ui.span(section.name, state.selected and "accent" or "muted"), #settled, state)
      end
      local _, label = organize.group(item)
      return rows.session(item, state, {
        right = several and { ui.span(projects.on(label, item.host), "sidebar.detail") } or nil, sessions = ctx.sessions,
      })
    end,
    copy = function(selected)
      local titles = {}
      for _, item in ipairs(selected) do
        if not item.kind then titles[#titles + 1] = conversation.title(item) end
      end
      return table.concat(titles, "\n")
    end,
    on_activate = function(item)
      if item.kind then
        organize.fold(section)
      else
        naive.sessions.focus(item.id)
      end
    end,
  }
end
