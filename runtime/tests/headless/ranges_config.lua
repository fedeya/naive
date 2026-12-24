naive.keymap.set({"x", "o"}, "iz", function(ctx)
  if ctx.text then
    assert(ctx.scope == "draft")
    return ctx.text:find("%a+", ctx.cursor)
  end
  assert(ctx.scope == "conversation")
  return 1, ctx.size
end)
naive.keymap.set("o", "ih", function(ctx)
  assert(ctx.mode == "o" and ctx.operator == "y" and ctx.register == "b")
  return ctx.cursor, ctx.cursor + ctx.count - 1
end, {scope = "draft"})
naive.keymap.set({"o", "v"}, "ie", function() return 1, 1 end, {scope = "draft"})
naive.keymap.set("n", "<leader>Z", function()
  naive.keymap.del({"o", "x"}, "iz")
end)
