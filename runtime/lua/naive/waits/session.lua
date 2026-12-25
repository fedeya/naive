-- Hold a scheduled prompt until another session finishes a turn.
local schedules = require("naive.schedules")
local M = {}
local kind = "session"
local outcomes = { done = "completed", interrupted = "interrupted", error = "failed" }

-- A session that delegated tasks gets another turn with their results.
local function expects(sessions, id)
  for _, child in ipairs(sessions) do
    if child.parent == id and child.links["naive:report"] == "pending" then return true end
  end
  return false
end

local function named(title)
  return title and title:gsub("[%s%c]+", " ") or "Untitled session"
end

-- What happened to a session, for the agent and for the row in the transcript.
---@param title? string
---@param uuid string
---@param what string
---@param short string
local function about(title, uuid, what, short)
  return ('Session "%s" (session_id %s) %s.'):format(named(title), uuid, what),
    naive.str.truncate(named(title), 24) .. " · " .. short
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
  return schedules.happened(kind, target.uuid, ended(target, outcome))
end

---Send a prompt to the calling session once another one finishes a turn.
---@param ctx Naive.AgentContext
---@param prompt string
---@param uuid string
function M.wait(ctx, prompt, uuid)
  local target
  for _, other in ipairs(naive.sessions.list()) do
    if other.uuid == uuid then target = other end
  end
  assert(target, "Unknown session")
  assert(target.id ~= ctx.session, "Choose another session")
  local reply = schedules.wait(ctx.session, {
    prompt = prompt, on = kind, key = target.uuid, name = target.title and named(target.title),
    when = ('when "%s" (session_id %s) finishes a turn'):format(named(target.title), target.uuid),
    state = target.busy and { running = true } or nil,
  })
  reply.note = not target.busy and "That session is idle now, so this waits for the end of its next turn." or nil
  return reply
end

---Run the prompts whose session stopped without saying so. A turn can end
---without its event, for example across a restart, and a deleted session never
---has another one.
function M.check()
  if naive.g.schedules == false then return end
  local sessions = naive.sessions.list()
  for _, item in ipairs(schedules.waiting(kind)) do
    local target
    for _, other in ipairs(sessions) do
      if other.uuid == item.key then target = other end
    end
    local function this(other, session) return other.id == item.id and session.id == item.session.id end
    local running = item.state and item.state.running
    if not target then
      schedules.happened(kind, this, about(item.name, item.key, "no longer exists", "deleted"))
    elseif target.busy and not running then
      item.state = { running = true }
      schedules.save(item.session.id, item)
    elseif not target.busy and running and outcomes[target.status]
      and not (target.status == "done" and expects(sessions, target.id)) then
      schedules.happened(kind, this, ended(target, outcomes[target.status]))
    end
  end
end

-- The same group as the schedules, so that clearing it stops every prompt of theirs.
local group = naive.group("schedules")
group:on("session.finish", function(event)
  if naive.g.schedules ~= false then M.finished(event.session, event.outcome) end
end, { desc = "Run prompts that waited for a turn" })
group:on("session.enter", function() M.check() end, { desc = "Check the sessions that prompts wait for" })

return M
