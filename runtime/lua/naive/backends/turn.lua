local survey = require("naive.backends.questions")
local M = {}

---@class Naive.PendingRequest
---@field id Naive.RpcId
---@field decide fun(action: string, text?: string): table?|fun()

---@param spec Naive.RequestSpec
function M.add(turn, id, decide, spec)
  turn.requests[spec.id] = { id = id, decide = decide }
  turn.run:request(spec)
end

function M.questions(turn, id, key, questions, field, decide)
  local spec = survey.build(questions, field, key)
  if not spec then
    return false
  end
  M.add(turn, id, function(action, text)
    return decide(survey.answers(questions, field, action, text))
  end, spec)
  return true
end

function M.respond(turn, run, key, action, text, reply)
  local pending = turn and turn.run == run and turn.requests[key]
  if not pending then
    return
  end
  local result = pending.decide(action, text)
  if not result then
    return
  end
  turn.requests[key] = nil
  if type(result) == "function" then
    run:resolved(key)
    return result()
  end
  reply(pending.id, result)
  run:resolved(key)
end

function M.resolved(turn, id)
  for key, pending in pairs(turn.requests) do
    if pending.id == id then
      turn.requests[key] = nil
      return turn.run:resolved(key)
    end
  end
end

function M.cancel_all(turn, cancel)
  for key, pending in pairs(turn.requests) do
    turn.requests[key] = nil
    cancel(pending.id)
    if not turn.finished then
      turn.run:resolved(key)
    end
  end
end

function M.usage(run, tokens)
  if tokens then
    run:signal { kind = "token_usage", tokens = tokens }
  end
end

function M.suggest(run, text)
  run:signal { kind = "prompt_suggestion", text = text }
end

---@param turn {run: Naive.Run, activity?: string}
---@param key? string
function M.activity(turn, key)
  if turn.activity == key then
    return
  end
  turn.activity = key
  turn.run:activity(key)
end

---@param id string
---@return Naive.ItemSnapshot
function M.compaction(id)
  return { id = id, kind = "compaction", title = "Context compacted", status = "completed" }
end

M.prompt = "Predict what the user would type next in their language and style. "
  .. "Return only their message in fewer than 20 words, or nothing if there is no clear next step. "
  .. "Ignore automated messages. Do not use tools."

return M
