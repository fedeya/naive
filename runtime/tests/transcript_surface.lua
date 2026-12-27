local parts = require("naive.components.conversation")
parts:before("queued", "transcript", function(ctx)
  return ctx.window:view()
end)
