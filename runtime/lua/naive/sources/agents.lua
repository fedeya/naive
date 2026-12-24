return {
  name = "agents",
  trigger = "@",
  scope = "start",
  complete = function(ctx)
    local items = {}
    local space = ctx.cursor == #ctx.text and " " or ""
    for _, name in ipairs(naive.backends.list()) do
      if name:sub(1, #ctx.query) == ctx.query then
        local label = ctx.trigger .. name
        items[#items + 1] = {
          insert = label .. space, label = label, detail = "Background task · same checkout",
        }
      end
    end
    return items
  end,
}
