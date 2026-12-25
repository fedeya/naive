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
  local settled = session.stage == "settled"
  local icon = conversation.icon(session)
  local padding = string.rep("  ", math.min(3, session.depth or 0))
  local indent = session.parent and padding .. "↳ " or ""
  local prs = github.label(session)
  return {
    {
      ui.span(state.selected and "▸ " or session.active and "› " or "  ", "accent"),
      ui.span(indent, "muted"),
      settled and ui.span(icon.text, "muted") or icon, ui.span(" "),
      ui.span(conversation.title(session),
        session.active and "accent" or settled and "muted" or "text"),
    },
    { ui.span("    " .. padding .. (session.parent and "  " or "") .. (prs ~= "" and prs .. " · " or "") .. projects.label(session), "muted") },
  }
end

---@param x integer
---@param y integer
local function menu(x, y)
  local label = " New session "
  ui.float {
    mode = "normal",
    keys = { n = { ["<CR>"] = pickers.new_session } },
    render = function()
      return {
        x = x, y = y, width = naive.str.width(label) + 2, height = 3,
        view = ui.frame { ui.text(label, { on_click = pickers.new_session }) },
      }
    end,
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
    on_right_click = menu,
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
