local ui = require("naive.ui")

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

---@param ctx Naive.Context
---@param components Naive.Components
---@param window? Naive.Node
---@return Naive.Node
return function(ctx, components, window)
  local header = components.header and components.header(ctx)
  local split, status

  -- The group calls this after the outer layout has reserved the status row.
  ---@type Naive.WindowRenderer
  local function render(win, visible)
    if win.resource.kind ~= "conversation" then return win:view() end
    local session
    for _, s in ipairs(ctx.sessions) do
      if s.conversation == win.resource then session = s break end
    end
    if not session then return win:view() end
    local draft = draft_window(visible, win.resource, ctx.last_conversation)
    -- Slots see the session of this window and its size.
    local area = setmetatable({
      width = win.width, height = win.height, active = session.id,
      session = session, draft = session.draft_resource,
    }, { __index = ctx })
    local rows = ui.slot("conversation.heading"):collect(area, win)
    if #rows == 0 and (win ~= draft or not session.active or not status) and win.height >= 4 then
      local position = require("naive.windows").position(win)
      if position then
        local line = { ui.span("  " .. position, win.focused and "normal" or "muted"), background = "panel" }
        rows[1] = ui.text({ line }, { height = 1 })
      end
    end
    local view = win:view()
    if win ~= draft then
      if #rows == 0 then return view end
      rows[#rows + 1] = view
      return ui.column(rows)
    end
    rows[#rows + 1] = view

    for _, row in ui.slot("conversation.prompt"):each(area, win) do rows[#rows + 1] = row end
    local pane = (split or session ~= ctx.session) and area or ctx
    if components.composer then rows[#rows + 1] = components.composer(pane) end
    return ui.column(rows)
  end

  if window and not window.render then window.render = render end
  local content = window or (components.transcript and components.transcript(ctx, render))
  local key = content and content.kind == "windows" and content.key
  split = key and ctx.splits[key]
  local zoomed = key and ctx.zoomed[key]
  local workspace = (zoomed and zoomed.kind ~= "conversation")
    or (window and window.resource.kind ~= "conversation")
  status = components.statusline and components.statusline(ctx, {
    scope = workspace and "workspace" or nil, header = header ~= nil and header ~= false,
  })
  local height = ctx.height
    - ui.cells(header and header.height or 0, ctx.height)
    - ui.cells(status and status.height or 0, ctx.height)
  ---@type Naive.Node[], Naive.Node[]
  local columns, main = {}, {}
  if content then main[1] = content end
  local sidebar_width = math.max(72, 30 + 2 * (content and ctx.collapse_below[content.key] or 0))
  if not naive.g.hide_sidebar and components.sidebar and (#main == 0 or (ctx.active and ctx.width >= sidebar_width)) then
    local sidebar = components.sidebar(ctx)
    if sidebar then
      if #main > 0 then sidebar.width = sidebar.width or 30 end
      columns[#columns + 1] = sidebar
    end
  end
  if #main > 0 then
    local bar = components.tabs and components.tabs(ctx)
    if bar then table.insert(main, 1, bar) end
    columns[#columns + 1] = ui.column(main)
  end
  if not window and ctx.active and ctx.width >= 98 and height >= 3 and #ctx.panels > 0 then
    ---@type Naive.Children
    local panels = { width = 0.26 }
    for i = 1, math.min(#ctx.panels, height // 3) do
      panels[i] = ctx.panels[i]
    end
    columns[#columns + 1] = ui.column(panels)
  end
  ---@type Naive.Node[]
  local rows = {}
  if header then rows[#rows + 1] = header end
  rows[#rows + 1] = ui.row(columns)
  if status then rows[#rows + 1] = status end
  return ui.column(rows)
end
