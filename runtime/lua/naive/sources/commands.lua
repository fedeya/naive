return {
  name = "commands",
  trigger = "/",
  scope = "start",
  complete = function(ctx)
    local commands = naive.commands.complete(ctx.query, ctx.session and ctx.session.options or {}, true, ctx.session and ctx.session.id)
    local naming = not ctx.query:find("%s")
    local items, side_index = {}, nil
    for i, command in ipairs(commands) do
      local text, detail = command.text, command.detail
      if command.shortcut then detail = detail .. "  " .. command.shortcut end
      if text == "side" then
        side_index = i
        text = "side "
        detail = "Open a side chat with an optional question"
      end
      items[i] = {
        insert = ctx.trigger .. text,
        label = naming and ctx.trigger .. command.label or command.label,
        detail = detail,
      }
    end
    if side_index and items[1].insert ~= ctx.trigger .. ctx.query then
      local entry = table.remove(items, side_index)
      table.insert(items, 1, entry)
    end
    return items
  end,
}
