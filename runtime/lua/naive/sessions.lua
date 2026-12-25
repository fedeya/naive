-- How sessions are organized. The host only stores the name of a stage.
local conversation = require("naive.conversation")

local M = {}

-- Only consider the first departure from a session created in this client.
-- Creation of the next session can arrive before its entry event.
local provisional = {}
local cleanup = naive.group("empty_sessions", { clear = true })

cleanup:on("session.create", function(event)
  local session = event.session
  if session.active and not session.parent then provisional[session.id] = true end
end)

cleanup:on("terminal.open_requested", function(event)
  provisional[event.session_id] = nil
end)

cleanup:on("session.backend_changed", function(event)
  provisional[event.session.id] = nil
end)

---@param session Naive.Session
local function empty(session)
  if session.active or session.status ~= "new" or session.saved or session.busy or session.send_failed
    or session.has_draft or session.title or session.stage or next(session.links)
    or session.cwd ~= session.root then return false end
  for _, tab in ipairs(naive.tabs.list(session.id)) do
    if tab.key or tab.name ~= "" then return false end
  end
  return true
end

local function discard_empty(id)
  -- Events are deferred. Check the live session again before deleting it.
  local candidate
  for _, session in ipairs(naive.sessions.list({ writable = true })) do
    if session.parent == id then return end
    if session.id == id then candidate = session end
  end
  if candidate and empty(candidate) then naive.sessions.delete(candidate.id) end
end

cleanup:on("session.enter", function(event)
  for id in pairs(provisional) do
    if id ~= event.session.id then
      provisional[id] = nil
      discard_empty(id)
    end
  end
end)

---Most recently updated first.
---@param a Naive.Session
---@param b Naive.Session
---@return boolean
function M.by_activity(a, b)
  if a.updated_at ~= b.updated_at then return a.updated_at > b.updated_at end
  return a.id > b.id
end

-- Keep children with their parent within each stage. A child in a different
-- stage stays visible even if its parent is folded under Settled.
---@param sessions Naive.Session[]
local function nested(sessions)
  table.sort(sessions, M.by_activity)
  local children = {}
  for _, session in ipairs(sessions) do
    if session.parent then children[session.parent] = {} end
  end
  if not next(children) then return sessions end
  local present = {}
  for _, session in ipairs(sessions) do present[session.id] = true end
  local roots = {}
  for _, session in ipairs(sessions) do
    local list = session.parent and present[session.parent] and children[session.parent] or roots
    list[#list + 1] = session
  end
  local rows = {}
  local function append(list, depth)
    for _, session in ipairs(list) do
      session.depth = depth
      rows[#rows + 1] = session
      if children[session.id] then append(children[session.id], depth + 1) end
    end
  end
  append(roots, 0)
  return rows
end

---@type table<Naive.Status, true>
local busy = { preparing = true, sending = true, working = true, needs_input = true }

---Whether a session belongs in the sidebar. A subagent leaves when it is done,
---and its parent still opens it. Replace this function to change the rule.
---@param session Naive.Session
---@return boolean
function M.listed(session)
  if not session.parent or not session.links["naive:subagent"] then return true end
  if session.active or busy[session.status] or session.queued or session.has_draft
    or (session.background or 0) > 0 then return true end
  -- Only the user hears about a task that does not report to its parent.
  return not session.links["naive:report"] and (session.unread or session.send_failed)
end

---@class Naive.Decoration
---@field mark? Naive.Span Shown before the title.
---@field detail? string Shown before the project.

---Named functions that add to a session's row in the sidebar. They run while
---it draws, so keep them quick and free of side effects.
---@type table<string, fun(session: Naive.Session, sessions: Naive.Session[]): Naive.Decoration?>
M.decorators = {}

---The lists follow the order of the sidebar, which leaves out the last one.
---@param sessions Naive.Session[]
---@return Naive.Session[] open
---@return Naive.Session[] settled
---@return Naive.Session[] done Subagents that are done.
function M.split(sessions)
  local by_id, listed = {}, {}
  for _, session in ipairs(sessions) do by_id[session.id] = session end
  for _, session in ipairs(sessions) do
    if M.listed(session) then
      -- A task keeps the ones that started it.
      while session and not listed[session.id] do
        listed[session.id] = true
        session = by_id[session.parent]
      end
    end
  end
  ---@type Naive.Session[], Naive.Session[], Naive.Session[]
  local open, settled, done = {}, {}, {}
  for _, session in ipairs(sessions) do
    local list = not listed[session.id] and done or session.stage == "settled" and settled or open
    list[#list + 1] = session
  end
  return nested(open), nested(settled), nested(done)
end

function M.interrupt()
  if not naive.sessions.interrupt() then naive.notify("No interruptible turn in the current session") end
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
  if session.stage == "settled" then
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
  local kept = session.saved and "Agents keep their own history" or nil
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

-- Cycle through open sessions in sidebar order.
---@param step 1|-1
local function cycle(step)
  local sessions, settled = M.split(naive.sessions.list())
  -- An active settled session appears below the open ones.
  for _, session in ipairs(settled) do
    if session.active then
      sessions[#sessions + 1] = session
      break
    end
  end
  if #sessions < 2 then return end
  for i, session in ipairs(sessions) do
    if session.active then
      return naive.sessions.focus(sessions[(i - 1 + step) % #sessions + 1].id)
    end
  end
end

function M.next() cycle(1) end
function M.previous() cycle(-1) end

return M
