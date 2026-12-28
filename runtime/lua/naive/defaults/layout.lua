local ui = require("naive.ui")
local conversation = require("naive.defaults.conversation")

local function navigation(ctx, components)
  local sidebar = components.sidebar and components.sidebar(ctx)
  if not sidebar then return end
  local width = sidebar.width
  sidebar.width = nil
  local settled = components.settled and components.settled(ctx)
  return settled and ui.column { sidebar, settled } or sidebar, width
end

naive.resources.register("sessions", {
  open = function(uri)
    if uri ~= "sessions://all" then return end
    return {
      title = "Sessions",
      setup = require("naive.session_rows").attach,
      render = function(win)
        win.state.sessions = win:key("sessions")
        win.state.settled = win:key("settled")
        local ctx = setmetatable({ width = win.width, height = win.height, window = win }, { __index = win.context })
        return navigation(ctx, {
          sidebar = require("naive.components.sidebar"),
          settled = require("naive.components.settled"),
        })
      end,
    }
  end,
})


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

  local tree = (not window or naive.tabs.bundled()) and naive.tabs.tree()
  if window and not tree and not window.render then window.render = render end
  local content = window or (components.transcript and components.transcript(ctx, render))
  local key = content and content.kind == "windows" and content.key
  split = key and ctx.splits[key]
  local zoomed = key and ctx.zoomed[key]
  if tree and tree.zoomed then
    zoomed = tree:get(tree.zoomed).resource
    if ctx.conversation_window then ctx.conversation_window.zoomed = true end
  end
  local workspace = (zoomed and zoomed.kind ~= "conversation")
    or (window and window.resource.kind ~= "conversation")
  if ctx.conversation_window then
    local win = ctx.conversation_window
    local read = ui.document_state("@window:" .. win.id .. ":naive.history")
    if read and read.buffer.resource == win.resource then
      local state = naive.resources.states(win.resource)[win.id]
      if state and state.reading then state.reading(win) end
      local growth = math.max(0, ctx.height - (state and state.screen_height or ctx.height))
      win.following = read.follow or read.rows <= read.height + growth
      if win.following and not read.anchor then win.cursor = nil end
    end
  end
  status = components.statusline and components.statusline(ctx, workspace and "workspace" or nil)
  local height = ctx.height
    - ui.cells(header and header.height or 0, ctx.height)
    - ui.cells(status and status.height or 0, ctx.height)
  local main
  if content then
    local bar = components.tabs and components.tabs(ctx)
    if tree and (window or (key and tree:get(key) and tree:get(key).resource)) then
      main = naive.tabs.render(ctx, render, bar)
      split = tree.root.children[tree.root.active].kind ~= "window"
    else
      main = ui.column { bar, content }
    end
  end
  local threshold = math.max(72, 31 + 2 * (key and ctx.collapse_below[key] or 0))
  local minimum = tree and tree:minima(ctx) or 1
  if minimum > 31 then threshold = math.max(threshold, 2 * minimum + 31) end
  if not naive.g.hide_sidebar and (not main or (ctx.active and ctx.width >= threshold)) then
    local sidebar, width = navigation(ctx, components)
    if sidebar and main then
      main = ui.split {
        key = "workspace.sessions", size = width or 30, min_first = 12, min_second = 24,
        sidebar, main,
      }
      split = true
    elseif sidebar then
      main = sidebar
    end
  end
  local columns = { main }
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
