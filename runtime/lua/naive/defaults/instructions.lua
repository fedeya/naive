naive.instructions.add("naive", function(ctx)
  if not next(ctx.tools) then return end
  local where = "You are running in Naive"
  if ctx.backend and ctx.backend ~= "" then
    where = where .. " through " .. ctx.backend
    if ctx.model and ctx.model ~= "" then where = where .. " (" .. ctx.model .. ")" end
  elseif ctx.model and ctx.model ~= "" then
    where = where .. " (" .. ctx.model .. ")"
  end
  return where .. ". Naive tools operate on this session. Ordinary coding tasks need no Naive tools."
end)
naive.instructions.add("skills", function(ctx) return naive.skills.instructions(ctx) end)
