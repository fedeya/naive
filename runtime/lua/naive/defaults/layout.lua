local ui = require("naive.ui")
local conversation = require("naive.defaults.conversation")
local windows = require("naive.windows")

-- The resource is shared. Each tab owns its window and its list cursors.
local navigator
local function sessions(win)
  win.state.sessions = win:key("sessions")
  win.state.settled = win:key("settled")
  return navigator()
end

local navigator_spec = {
  uri = "sessions://all", scope = "client", title = "Sessions", render = sessions,
  on_dismiss = windows.dismiss,
}

local function navigation(ctx, components)
  local sidebar = components.sidebar and components.sidebar(ctx)
  if not sidebar then return end
  local width = sidebar.width
  sidebar.width = nil
  local settled = components.settled and components.settled(ctx)
  return settled and ui.column { sidebar, settled } or sidebar, width
end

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
  local view, width
  navigator = function()
    if not view then view, width = navigation(ctx, components) end
    return view
  end
  local sidebar_width = math.max(72, 31 + 2 * (key and ctx.collapse_below[key] or 0))
  if not naive.g.hide_sidebar and (not content or (ctx.active and ctx.width >= sidebar_width))
    and not windows.hidden(key) and navigator() then
    if key then
      content.left = { resource = naive.resources.get_or_create(navigator_spec), width = width or 30 }
      split = true
    else
      if content then view.width = width or 30 end
      columns[#columns + 1] = view
    end
  end
  if content then
    local bar = components.tabs and components.tabs(ctx)
    if bar and key and content.left and not content.header then
      content.header = bar
    elseif bar then
      table.insert(main, 1, bar)
    end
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
