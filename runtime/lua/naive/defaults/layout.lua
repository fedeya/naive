local ui = naive.ui

return function(ctx)
  local columns = {}
  if ctx.width >= 72 and ui.sidebar then
    local sidebar = ui.sidebar(ctx)
    if sidebar then
      sidebar.width = sidebar.width or 29
      columns[#columns + 1] = sidebar
    end
  end

  columns[#columns + 1] = ui.column { ctx.transcript, ctx.prompt }
  if ctx.width >= 98 and #ctx.panels > 0 then
    local panels = { width = 26 }
    for i = 1, math.min(#ctx.panels, ctx.height // 3) do
      panels[i] = ctx.panels[i]
    end
    columns[#columns + 1] = ui.column(panels)
  end
  return ui.row(columns)
end
