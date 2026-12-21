local ui = require("naive.ui")
local pickers = require("naive.pickers")

---@type table<Naive.Status, { [1]: string, [2]: Naive.Style }>
local activity = {
  saved = { "·", "muted" },
  loading = { "◌", "info" },
  new = { "·", "muted" },
  error = { "!", "warning" },
  needs_input = { "!", "warning" },
  sending = { "◌", "info" },
  working = { "●", "info" },
  done = { "✓", "accent" },
  interrupted = { "■", "muted" },
}

---@param session Naive.Session
---@param state Naive.RowState
---@return Naive.Line[]
local function render(session, state)
  local icon = activity[session.status]
  local title = session.title or (session.saved and "Saved session")
    or session.preview or "New session"
  return {
    {
      ui.span(state.selected and "▸ " or session.active and "› " or "  ", "accent"),
      ui.span(icon[1] .. " ", icon[2]),
      ui.span(title, session.active and "accent" or "text"),
    },
    { ui.span(("    #%d  %s"):format(session.id, session.project), "muted") },
  }
end

---@param ctx Naive.Context
---@return Naive.Node
return function(ctx)
  return ui.list {
    key = "sessions",
    title = "Sessions",
    heading = "  Sessions  " .. #ctx.sessions,
    button = "  + New session  " .. (naive.keymap.hint(pickers.new_session) or ""),
    on_button = pickers.new_session,
    items = ctx.sessions,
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
