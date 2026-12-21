local ui = require("naive.ui")

return function(ctx)
  if not ctx.session then return ui.surface(ctx.surfaces.transcript) end
  return ui.window { key = "transcript", resource = ctx.session.conversation }
end
