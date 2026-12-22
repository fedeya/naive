local ui = require("naive.ui")
local conversation = require("naive.conversation")
local pickers = require("naive.pickers")

---@param session Naive.Session
---@param state Naive.RowState
---@return Naive.Line[]
local function render(session, state)
  return {
    {
      ui.span(state.selected and "▸ " or session.active and "› " or "  ", "accent"),
      conversation.icon(session), ui.span(" "),
      ui.span(conversation.title(session), session.active and "accent" or "text"),
    },
    { ui.span(("    #%d  %s"):format(session.id, session.project), "muted") },
  }
end

---@param ctx Naive.Context
---@return Naive.Node
return function(ctx)
  local sessions = table.move(ctx.sessions, 1, #ctx.sessions, 1, {})
  table.sort(sessions, function(a, b)
    if a.updated_at ~= b.updated_at then return a.updated_at > b.updated_at end
    return a.id > b.id
  end)
  return ui.list {
    key = "sessions",
    title = "Sessions",
    heading = "  Sessions  " .. #ctx.sessions,
    button = "  + New session  " .. (naive.keymap.hint(pickers.new_session) or ""),
    on_button = pickers.new_session,
    items = sessions,
    active = ctx.active,
    follow_active = true,
    row_height = 2,
    render = render,
    ---@param session Naive.Session
    on_activate = function(session)
      naive.sessions.focus(session.id)
    end,
  }
end
