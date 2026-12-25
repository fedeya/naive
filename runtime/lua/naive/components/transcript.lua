local ui = require("naive.ui")

---@param ctx Naive.Context
---@param render? Naive.WindowRenderer
---@return Naive.Node
return function(ctx, render)
  if not ctx.session then return ui.surface(ctx.surfaces.transcript) end
  local key, resource = naive.tabs.workspace(ctx)
  return ui.windows { key = key, resource = resource, reveal = ctx.reveal_conversation, render = render }
end
