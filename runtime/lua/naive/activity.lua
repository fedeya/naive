local M = {}

local advertised = {
  queued = "preparing",
  sending = "sending",
  running = "working",
  needs_input = "needs_input",
}

local setup_states = {
  running = "preparing",
  failed = "error",
  deferred = "new",
}

local results = {
  completed = "done",
  interrupted = "interrupted",
  failed = "error",
}

local histories = {
  unloaded = "saved",
  loading = "loading",
  ready = "new",
  failed = "error",
}

local turn_statuses = {
  queued = "preparing",
  sending = "sending",
  running = "working",
  completed = "done",
  interrupted = "interrupted",
  failed = "error",
}

---@param session Naive.Session
---@return Naive.Status
function M.of(session)
  if session.advertised then
    return advertised[session.advertised] or session.advertised
  end
  local setup = session.setup
  if setup then
    local state = setup_states[setup.state]
    if state then
      return state
    end
  end
  if session.history == "failed" then
    return "error"
  end
  if not session.active_turn and session.last_result then
    return results[session.last_result] or session.last_result
  end
  local turn = session.latest_turn
  if not turn then
    return histories[session.history] or "new"
  end
  if turn.requests then
    return "needs_input"
  end
  return turn_statuses[turn.status] or turn.status
end

return M
