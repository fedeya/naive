local ui = require("naive.ui")
local parts = require("naive.components.conversation")

local function empty() end

-- A session has a single draft. Keep it on the last conversation when a
-- terminal takes focus, falling back to the first visible copy after a close.
local function draft_window(visible, resource, last)
  local first
  for _, win in ipairs(visible) do
    if win.resource == resource then
      if win.id == last then return win end
      first = first or win
    end
  end
  return first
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
  -- Existing setup callbacks size the composer and queue against the full
  -- workspace outside splits. Requests always use the window dimensions.
  local pane = (split or session ~= ctx.session) and area or ctx
  local function owned(draw, context)
    if win ~= draft or not draw then return empty end
    return function() return draw(context) end
  end
  area.queued = owned(components.queued, pane)
  area.requests = owned(components.requests, area)
  area.composer = owned(components.composer, pane)

  -- A hand-built history has no implicit activity row. The caller can put
  -- live text anywhere in the column, or opt into the auto-sized footer.
  function area.history(opts)
    opts = opts or {}
    local node = win:view()
    node.projection = opts.render
    local footer, sessions = opts.footer, area.sessions
    node.footer = footer and function(turn)
      turn.sessions = sessions
      return footer(turn)
    end or false
    return node
  end

  function area.activity(opts)
    opts = opts or {}
    local render = opts.render or naive.transcript.footer
    if not render or not session.active then return end
    if not opts.render and not session.busy then return end
    return ui.text(render, { context = "turn", height = opts.height or 1 })
  end

  if components.conversation then return components.conversation(area, parts) end
  return ui.column(parts:render(area))
end
