local ui = require("naive.ui")
local parts = require("naive.components.conversation")

local function empty() end

local function draft_window(visible, resource, last)
  local first, focused
  for _, win in ipairs(visible) do
    if win.resource == resource then
      if win.id == last then return win end
      if win.group == win.context.focused_group then focused = win end
      first = first or win
    end
  end
  return focused or first
end

return function(ctx, components, win, visible, status, split)
  if win.resource.kind ~= "conversation" then return win:view() end
  local session
  for _, s in ipairs(ctx.sessions) do
    if s.conversation == win.resource then session = s break end
  end
  if not session then return win:view() end
  local draft = draft_window(visible, win.resource, ctx.last_conversation)
  ---@type Naive.ConversationContext
  local area = setmetatable({
    width = win.width, height = win.height, active = session.id,
    session = session, draft = session.draft_resource, window = win, following = win.following,
    owns_draft = win == draft, statusline = not not status,
  }, { __index = ctx })
  local pane = (split or session ~= ctx.session) and area or ctx
  local function owned(draw, context)
    if win ~= draft or not draw then return empty end
    return function() return draw(context) end
  end
  area.queued = owned(components.queued, area)
  area.requests = owned(components.requests, area)
  area.composer = owned(components.composer, pane)

  function area.history(opts)
    if not session.ready and not session.queued then return require("naive.components.setup")(area) end
    return require("naive.history")(area, opts or {})
  end

  function area.activity(opts)
    opts = opts or {}
    local render = opts.render or naive.transcript.footer
    if not render then return end
    if not opts.render and not session.busy then return end
    local function live(turn)
      turn.sessions = ctx.sessions
      return render(turn)
    end
    return ui.text(live, { context = "turn", height = opts.height or 1, dim_with = win:key("naive.history") })
  end

  if components.conversation then return components.conversation(area, parts) end
  return ui.column(parts:render(area))
end
