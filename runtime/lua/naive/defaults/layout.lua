local ui = require("naive.ui")

---@param ctx Naive.Context
---@param components Naive.Components
---@param terminal_tab? boolean
---@return Naive.Node
return function(ctx, components, terminal_tab)
  local header = components.header and components.header(ctx)
  local status = components.statusline and components.statusline(ctx)
  local height = ctx.height - (header and header.height or 0) - (status and status.height or 0)
  ---@type Naive.Node[], Naive.Node[]
  local columns, main = {}, {}
  if terminal_tab then
    main[1] = { kind = "tab" }
  else
    for _, component in ipairs({ components.transcript, components.requests, components.composer }) do
      if component then main[#main + 1] = component(ctx) end
    end
  end
  if not naive.g.hide_sidebar and components.sidebar and (#main == 0 or (ctx.active and ctx.width >= 72)) then
    local sidebar = components.sidebar(ctx)
    if sidebar then
      if #main > 0 then sidebar.width = sidebar.width or 29 end
      columns[#columns + 1] = sidebar
    end
  end
  if #main > 0 then
    if ctx.surfaces.tab_bar then
      table.insert(main, 1, ui.surface(ctx.surfaces.tab_bar, { height = 1 }))
    end
    columns[#columns + 1] = ui.column(main)
  end
  if not terminal_tab and ctx.active and ctx.width >= 98 and height >= 3 and #ctx.panels > 0 then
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
