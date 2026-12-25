local ui = require("naive.ui")

---@param ctx Naive.Context
---@param render? Naive.WindowRenderer
---@return Naive.Node
return function(ctx, render)
  if not ctx.session then return ui.surface(ctx.surfaces.transcript) end
  return ui.windows { key = "transcript", resource = (ctx.host or ctx.session).conversation, render = render }
end
