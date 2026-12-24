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
  local transcript = not window and components.transcript and components.transcript(ctx)
  local chat = transcript and transcript.kind == "window" and ctx.session
    and transcript.resource == ctx.session.conversation
  local custom = transcript and transcript.kind == "windows"
  local split = (chat or custom) and ctx.splits[transcript.key]
  local status = components.statusline and components.statusline(ctx, (window or split) and "workspace" or nil)
  local height = ctx.height - (header and header.height or 0) - (status and status.height or 0)
  ---@type Naive.Node[], Naive.Node[]
  local columns, main = {}, {}
  if window or custom then
    main[1] = window or transcript
  elseif chat then
    local draft
    main[1] = ui.windows {
      key = transcript.key, resource = transcript.resource, title = transcript.title,
      width = transcript.width, height = transcript.height, follow = transcript.follow,
      projection = transcript.render,
      render = function(win, visible)
        if win.resource ~= transcript.resource then return win:view() end
        draft = draft or draft_window(visible, transcript.resource, ctx.last_conversation)
        if win ~= draft then return win:view() end
        local pane = split and setmetatable({ width = win.width, height = win.height }, { __index = ctx }) or ctx
        local controls
        if split and win.height >= 8 and components.agent_status then controls = components.agent_status(pane) end
        local rows = { win:view() }
        if components.queued then rows[#rows + 1] = components.queued(pane) end
        if components.requests then rows[#rows + 1] = components.requests(pane) end
        if components.composer then rows[#rows + 1] = components.composer(pane, controls or status) end
        rows[#rows + 1] = controls
        return ui.column(rows)
      end,
    }
  else
    if transcript then main[1] = transcript end
    if components.requests then main[#main + 1] = components.requests(ctx) end
    if components.composer then main[#main + 1] = components.composer(ctx, status) end
  end
  if not naive.g.hide_sidebar and components.sidebar and (#main == 0 or (ctx.active and ctx.width >= 72)) then
    local sidebar = components.sidebar(ctx)
    if sidebar then
      if #main > 0 then sidebar.width = sidebar.width or 29 end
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
    local panels = { width = 26 }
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
