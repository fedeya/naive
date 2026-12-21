local ui = require("naive.ui")

return function(ctx)
  return ui.surface(ctx.surfaces.statusline, { height = 1 })
end
