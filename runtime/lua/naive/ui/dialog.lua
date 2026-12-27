local ui = naive.ui

---@param ctx Naive.FloatContext
---@param spec Naive.Dialog
---@return Naive.FloatView view
---@return integer visible Rows left for the contents.
return function(ctx, spec)
  local width = math.max(3, math.min(ctx.width, ui.cells(spec.width, ctx.width)))
  local limit = math.max(3, math.min(ctx.height, ui.cells(spec.max_height or ctx.height, ctx.height)))
  local scrolls = spec.rows + 2 > limit
  local space = (spec.rows + 6 <= limit or scrolls and limit >= 16) and 1 or 0
  local height = math.max(3, math.min(limit, spec.rows + 2 + 4 * space))
  local card = {}
  for _, key in ipairs { 1, "title", "status", "hints", "margin", "inset" } do
    card[key] = spec[key]
  end
  card.width, card.height, card.pad, card.gap = width, height, space, space
  return {
    x = spec.x,
    y = spec.y,
    anchor = spec.anchor,
    dim = spec.dim,
    width = width,
    height = height,
    view = ui.card(card),
  },
    height - 2 - 4 * space
end
