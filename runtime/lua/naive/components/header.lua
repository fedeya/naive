local ui = require("naive.ui")

return function(ctx)
  return ui.surface(ctx.surfaces.header, { height = 1 })
end
