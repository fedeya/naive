local ui = require("naive.ui")
local conversation = require("naive.defaults.conversation")

---@param ctx Naive.Context
---@param components Naive.Components
---@param window? Naive.Node
---@return Naive.Node
return function(ctx, components, window)
  local header = components.header and components.header(ctx)
  local split, status
  local function render(win, visible)
    return conversation(ctx, components, win, visible, status, split)
  end

  if window and not window.render then window.render = render end
  local content = window or (components.transcript and components.transcript(ctx, render))
  local key = content and content.kind == "windows" and content.key
  split = key and ctx.splits[key]
  local zoomed = key and ctx.zoomed[key]
  local workspace = (zoomed and zoomed.kind ~= "conversation")
    or (window and window.resource.kind ~= "conversation")
  status = components.statusline and components.statusline(ctx, workspace and "workspace" or nil)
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
      -- What is settled stays at the bottom, out of the way.
      local settled = components.settled and components.settled(ctx)
      if settled then
        local width = sidebar.width
        sidebar.width = nil
        sidebar = ui.column { sidebar, settled }
        sidebar.width = width
      end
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
