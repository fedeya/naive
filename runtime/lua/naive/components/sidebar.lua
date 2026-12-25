local ui = require("naive.ui")
local conversation = require("naive.conversation")
local projects = require("naive.projects")
local pickers = require("naive.pickers")
local github = require("naive.github")
local organize = require("naive.sessions")

-- Session IDs start at one, so overrides can still sort every row by ID.
local SETTLED = 0
local expanded = false

---@param session Naive.Session
---@param sessions Naive.Session[]
---@return Naive.Span[] marks
---@return string details
local function decorate(session, sessions)
  local names, marks, details = {}, {}, {}
  for name in pairs(organize.decorators) do names[#names + 1] = name end
  table.sort(names)
  for _, name in ipairs(names) do
    local extra = organize.decorators[name](session, sessions)
    if extra and extra.mark then
      marks[#marks + 1] = extra.mark
      marks[#marks + 1] = ui.span(" ")
    end
    if extra and extra.detail then details[#details + 1] = extra.detail .. " · " end
  end
  return marks, table.concat(details)
end

---@param session Naive.Session
---@param state Naive.RowState
---@param sessions Naive.Session[]
---@return Naive.ListRows
local function render(session, state, sessions)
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
  local prs = github.label(session)
  local marks, details = decorate(session, sessions)
  local title = {
    ui.span(state.selected and "▸ " or session.active and "› " or "  ", "accent"),
    ui.span(indent, "muted"),
    settled and ui.span(icon.text, "muted") or icon, ui.span(" "),
  }
  table.move(marks, 1, #marks, #title + 1, title)
  title[#title + 1] = ui.span(conversation.title(session),
    session.active and "sidebar.active" or settled and "muted" or "text")
  return {
    background = background,
    title,
    { ui.span("    " .. padding .. (session.parent and "  " or "") .. details
      .. (prs ~= "" and prs .. " · " or "") .. projects.label(session), "sidebar.detail") },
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
    render = function(session, state) return render(session, state, ctx.sessions) end,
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
