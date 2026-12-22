-- How sessions are organized. The host only stores the name of a stage.
local conversation = require("naive.conversation")

local M = {}

---A settled session comes back on its own as soon as it has new activity.
---@param session Naive.Session
---@return boolean
function M.is_settled(session)
  return session.stage == "settled" and session.updated_at <= session.staged_at
end

---Most recently updated first.
---@param a Naive.Session
---@param b Naive.Session
---@return boolean
function M.by_activity(a, b)
  if a.updated_at ~= b.updated_at then return a.updated_at > b.updated_at end
  return a.id > b.id
end

---Both lists follow the order of the sidebar.
---@param sessions Naive.Session[]
---@return Naive.Session[] open
---@return Naive.Session[] settled
function M.split(sessions)
  ---@type Naive.Session[], Naive.Session[]
  local open, settled = {}, {}
  for _, session in ipairs(sessions) do
    local list = M.is_settled(session) and settled or open
    list[#list + 1] = session
  end
  table.sort(open, M.by_activity)
  table.sort(settled, M.by_activity)
  return open, settled
end

---The session under the cursor in the sidebar, or else the current one.
---@return Naive.Session?
local function target()
  local cursor = naive.ui.cursor()
  local browsing = cursor ~= nil and cursor.list == "sessions"
  for _, session in ipairs(naive.sessions.list()) do
    if browsing and session.id == cursor.id or not browsing and session.active then
      return session
    end
  end
  naive.notify(browsing and "Move to a session first" or "Open a session first")
end

---@type table<Naive.Status, true>
local busy = { preparing = true, sending = true, working = true, needs_input = true }

---@param session Naive.Session
---@param verb string
---@return boolean
local function in_progress(session, verb)
  if not busy[session.status] then return false end
  naive.notify("Session in progress · interrupt it before " .. verb)
  return true
end

---Leave the current session for the one that takes its place in the sidebar.
---@param session Naive.Session
local function leave(session)
  if not session.active then return end
  local open = M.split(naive.sessions.list())
  for i, other in ipairs(open) do
    if other.id == session.id then
      local next = open[i + 1] or open[i - 1]
      if next then naive.sessions.focus(next.id) end
      return
    end
  end
  if open[1] then naive.sessions.focus(open[1].id) end
end

---Settle a session, or reopen it if it already is.
function M.settle()
  local session = target()
  if not session then return end
  local title = naive.str.truncate(conversation.title(session), 40)
  if M.is_settled(session) then
    naive.sessions.set_stage(session.id)
    return naive.notify("Reopened · " .. title)
  end
  if in_progress(session, "settling") then return end
  naive.sessions.set_stage(session.id, "settled")
  naive.notify("Settled · " .. title)
  leave(session)
end

---Ask first, because there is no way back.
function M.delete()
  local session = target()
  if not session or in_progress(session, "deleting") then return end
  local title = conversation.title(session)
  local kept = session.saved and conversation.agent(session.provider) .. " keeps its own history" or nil
  if session.cwd ~= session.root then
    kept = (kept and kept .. " · " or "") .. "the worktree stays on disk"
  end
  naive.ui.select({ "Delete session", "Keep session" }, {
    header = "Delete session", prompt = title, action = "choose",
    format_item = function(choice)
      return choice, choice == "Delete session" and (kept or "Its draft is lost") or nil
    end,
  }, function(choice)
    if choice ~= "Delete session" then return end
    -- The session can change while the dialog is open.
    for _, current in ipairs(naive.sessions.list()) do
      if current.id == session.id then
        if in_progress(current, "deleting") then return end
        naive.sessions.delete(current.id)
        naive.notify("Deleted · " .. naive.str.truncate(title, 40))
        return leave(current)
      end
    end
  end)
end

-- Cycle in creation order, without the settled ones.
---@param step 1|-1
local function cycle(step)
  ---@type Naive.Session[], integer?
  local sessions, position = {}, nil
  for _, session in ipairs(naive.sessions.list()) do
    if session.active or not M.is_settled(session) then
      sessions[#sessions + 1] = session
      if session.active then position = #sessions end
    end
  end
  if position and #sessions > 1 then
    naive.sessions.focus(sessions[(position - 1 + step) % #sessions + 1].id)
  end
end

function M.next() cycle(1) end
function M.previous() cycle(-1) end

return M
