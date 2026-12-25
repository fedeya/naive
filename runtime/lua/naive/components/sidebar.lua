local ui = require("naive.ui")
local conversation = require("naive.conversation")
local projects = require("naive.projects")
local pickers = require("naive.pickers")
local github = require("naive.github")
local schedules = require("naive.schedules")
local organize = require("naive.sessions")

-- Session IDs start at one, so overrides can still sort every row by ID.
local SETTLED = 0
local expanded = false

---@param session Naive.Session
---@param state Naive.RowState
---@return Naive.ListRows
local function render(session, state)
  local background = state.selected and "sidebar.selected" or state.active and "sidebar.current" or nil
  if session.id == SETTLED then
    ---@cast session unknown
    return {
      background = background,
      "",
      { ui.span(("  %s Settled  %d"):format(expanded and "▾" or "▸", session.count),
        state.selected and "accent" or "muted") },
    }
  end
  local settled = session.stage == "settled"
  local icon = conversation.icon(session)
  local padding = string.rep("  ", math.min(3, session.depth or 0))
  local indent = session.parent and padding .. "↳ " or ""
  -- What the session has, then what it waits for, then where it is.
  local details = { github.label(session), schedules.label(session), projects.label(session) }
  for i = #details, 1, -1 do
    if details[i] == "" then table.remove(details, i) end
  end
  return {
    background = background,
    {
      ui.span(state.selected and "▸ " or session.active and "› " or "  ", "accent"),
      ui.span(indent, "muted"),
      settled and ui.span(icon.text, "muted") or icon, ui.span(" "),
      ui.span(conversation.title(session),
        session.active and "sidebar.active" or settled and "muted" or "text"),
    },
    { ui.span("    " .. padding .. (session.parent and "  " or "") .. table.concat(details, " · "), "sidebar.detail") },
  }
end

---@param ctx Naive.Context
---@return Naive.Node
return function(ctx)
  local items, settled = organize.split(ctx.sessions)
  local open = #items
  if #settled > 0 then
    items[#items + 1] = { id = SETTLED, count = #settled }
    for _, session in ipairs(settled) do
      -- The current session is always on the list.
      if expanded or session.active then items[#items + 1] = session end
    end
  end
  return ui.list {
    key = "sessions",
    title = "Sessions",
    heading = "  Sessions  " .. open,
    button = " + ",
    on_button = pickers.new_session,
    items = items,
    active = ctx.active,
    follow_active = true,
    row_height = 2,
    render = render,
    -- Leave out the status icons and the indentation.
    copy = function(selected)
      local titles = {}
      for _, session in ipairs(selected) do
        if session.id ~= SETTLED then titles[#titles + 1] = conversation.title(session) end
      end
      return table.concat(titles, "\n")
    end,
    ---@param session Naive.Session
    on_activate = function(session)
      if session.id == SETTLED then
        expanded = not expanded
      else
        naive.sessions.focus(session.id)
      end
    end,
  }
end
