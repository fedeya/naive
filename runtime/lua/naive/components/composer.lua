local ui = require("naive.ui")

return function(ctx)
  if not ctx.active then return nil end
  return ui.surface(ctx.surfaces.prompt, { height = 3 })
end
