-- Hold a scheduled prompt until another session finishes a turn.
local schedules = require("naive.schedules")
local M = {}
local name = "session_id"
local outcomes = { done = "completed", interrupted = "interrupted", error = "failed" }

-- A session that delegated tasks gets another turn with their results.
local function expects(sessions, id)
  for _, child in ipairs(sessions) do
    if child.parent == id and child.links["naive:report"] == "pending" then return true end
  end
  return false
end

-- What happened to a session, for the agent and for the row in the transcript.
---@param title? string
---@param uuid string
---@param what string
---@param short string
local function about(title, uuid, what, short)
  title = title and title:gsub("[%s%c]+", " ") or "Untitled session"
  return ('Session "%s" (session_id %s) %s.'):format(title, uuid, what), naive.str.truncate(title, 24) .. " · " .. short
end

---@param target Naive.Session
---@param outcome string
local function ended(target, outcome)
  local background = (target.background or 0) > 0 and ", with background work still running" or ""
  return about(target.title, target.uuid, "finished its turn: " .. outcome .. background, outcome)
end

---Run the prompts that waited for a turn of this session.
---@param target Naive.Session As it was when the turn ended.
---@param outcome Naive.Outcome
---@return integer count
function M.finished(target, outcome)
  if outcome == "completed" and expects(naive.sessions.list(), target.id) then return 0 end
  return schedules.happened(name, target.uuid, ended(target, outcome))
end

schedules.triggers[name] = {
  argument = "Run once when this session finishes a turn. From list_sessions or an @ mention.",
  start = function(session, uuid)
    local target
    for _, other in ipairs(naive.sessions.list()) do
      if other.uuid == uuid then target = other end
    end
    assert(target, "Unknown session")
    assert(target.id ~= session.id, "Choose another session")
    return {
      key = target.uuid, name = target.title, state = target.busy and { running = true } or nil,
      note = not target.busy and "That session is idle now, so this waits for the end of its next turn." or nil,
    }
  end,
  describe = function(item, ids)
    return "when " .. (ids and "session " .. item.key or item.name or "a session") .. " finishes a turn"
  end,
  -- A turn can end without its event, for example across a restart.
  watch = function(waits)
    local sessions = naive.sessions.list()
    for _, item in ipairs(waits) do
      local target
      for _, other in ipairs(sessions) do
        if other.uuid == item.key then target = other end
      end
      local function this(other, session) return other.id == item.id and session.id == item.session.id end
      local running = item.state and item.state.running
      if not target then
        schedules.happened(name, this, about(item.name, item.key, "no longer exists", "deleted"))
      elseif target.busy and not running then
        item.state = { running = true }
        schedules.save(item.session.id, item)
      elseif not target.busy and running and outcomes[target.status]
        and not (target.status == "done" and expects(sessions, target.id)) then
        schedules.happened(name, this, ended(target, outcomes[target.status]))
      end
    end
  end,
}

naive.group("schedules"):on("session.finish", function(event)
  if naive.g.schedules ~= false then M.finished(event.session, event.outcome) end
end, { desc = "Run prompts that waited for a turn" })

return M
