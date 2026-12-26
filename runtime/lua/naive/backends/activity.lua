-- Resumed streams can send a delta per token. Only report transitions.
---@param turn {run: Naive.Run, activity?: string}
---@param key? string
return function(turn, key)
  if turn.activity == key then return end
  turn.activity = key
  turn.run:activity(key)
end
