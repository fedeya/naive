naive.instructions.add("naive", function(ctx)
  if next(ctx.tools) then return "You are running in Naive. Naive tools operate on this session." end
end)
naive.instructions.add("skills", function(ctx) return naive.skills.instructions(ctx) end)
