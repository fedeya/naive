local ui = require("naive.ui")

---@param ctx Naive.Context
---@return Naive.Node
return function(ctx)
  return ui.surface(ctx.surfaces.header, { height = 1 })
end
