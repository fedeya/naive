local ui = require("naive.ui")
local parts = require("naive.components.conversation")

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
  function area.draft_part(name)
    local draw = components[name]
    if win == draft and draw then return draw(name == "requests" and area or pane) end
  end
  if components.conversation then return components.conversation(area, parts) end
  return ui.column(parts:render(area))
end
