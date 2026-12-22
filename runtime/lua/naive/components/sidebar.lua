local ui = require("naive.ui")
local conversation = require("naive.conversation")
local pickers = require("naive.pickers")
local organize = require("naive.sessions")

-- Session IDs start at one, so overrides can still sort every row by ID.
local SETTLED = 0
local expanded = false

---@param session Naive.Session
---@param state Naive.RowState
---@return Naive.Line[]
local function render(session, state)
  if session.id == SETTLED then
    ---@cast session unknown
    return {
      "",
      { ui.span(("  %s Settled  %d"):format(expanded and "▾" or "▸", session.count),
        state.selected and "accent" or "muted") },
    }
  end
  local settled = organize.is_settled(session)
  local icon = conversation.icon(session)
  return {
    {
      ui.span(state.selected and "▸ " or session.active and "› " or "  ", "accent"),
      settled and ui.span(icon.text, "muted") or icon, ui.span(" "),
      ui.span(conversation.title(session),
        session.active and "accent" or settled and "muted" or "text"),
    },
    { ui.span(("    #%d  %s"):format(session.id, session.project), "muted") },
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
    button = "  + New session  " .. (naive.keymap.hint(pickers.new_session) or ""),
    on_button = pickers.new_session,
    items = items,
    active = ctx.active,
    follow_active = true,
    row_height = 2,
    render = render,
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
