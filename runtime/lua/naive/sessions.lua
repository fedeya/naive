local conversation = require("naive.conversation")
local idle = require("naive.idle")
local projects = require("naive.projects")

local M = {}

local provisional = {}
local cleanup = naive.scope("empty_sessions", { clear = true, role = "client" })

local function keep(id)
  if provisional[id] then
    provisional[id]()
    provisional[id] = nil
  end
end

cleanup:on(naive.sessions.events.created, function(event)
  local session = event.session
  if session.active and not session.parent then
    local id = session.id
    keep(id)
    provisional[id] = cleanup:watch(naive.sessions.state(session), function(current, previous)
      if current.provider ~= previous.provider then keep(id) end
    end)
  end
end)

cleanup:on(naive.terminals.open_requested, function(event)
  keep(event.session_id)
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
  local candidate
  for _, session in ipairs(naive.sessions.list({ writable = true })) do
    if session.parent == id then return end
    if session.id == id then candidate = session end
  end
  if candidate and empty(candidate) then naive.sessions.delete(candidate.id) end
end

cleanup:watch(naive.workspace.active_session, function(active)
  for id in pairs(provisional) do
    if id ~= active then
      keep(id)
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

---Show subagents on demand or when the user has to intervene.
---@param session Naive.Session
---@return boolean
function M.listed(session)
  return not idle.subagent(session) or session.active or conversation.status(session) == "needs_input" or session.send_failed == true
end

---@class Naive.Decoration
---@field mark? Naive.Span Shown before the title.
---@field detail? string Shown at the end of the row.

---Named functions that add to a session's row in the sidebar. They run while
---it draws, so keep them quick and free of side effects.
---@type table<string, fun(session: Naive.Session, sessions: Naive.Session[]): Naive.Decoration?>
M.decorators = {}

---The lists follow the order of the sidebar, which leaves out the last one.
---@param sessions Naive.Session[]
---@return Naive.Session[] open
---@return Naive.Session[] settled
---@return Naive.Session[] done Sessions left out of the sidebar.
function M.split(sessions)
  local pending = idle.pending(sessions)
  local by_id, listed = {}, {}
  for _, session in ipairs(sessions) do by_id[session.id] = session end
  for _, session in ipairs(sessions) do
    session.waiting = not session.busy and idle.waiting(session, pending)
    if M.listed(session) then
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

---@class Naive.SessionSection
---@field name string
---@field match? fun(session: Naive.Session): boolean
---@field folded? boolean Start folded. The current session stays visible.
---@field mark? Naive.Span Count its sessions on the row of a folded project.

---Where the open sessions of a project go, in display order. A session joins
---the first section that matches. Edit the list or call `add_section`.
---@type Naive.SessionSection[]
M.sections = {
  {
    name = "Needs you", mark = conversation.icons.needs_input,
    match = function(session)
      if session.send_failed or (session.unread and not session.waiting) then return true end
      return not session.finished and (conversation.status(session) == "needs_input" or session.status == "error")
    end,
  },
  {
    name = "Working", mark = conversation.icons.working,
    match = function(session) return busy[session.status] end,
  },
  {
    name = "Waiting", mark = conversation.icons.waiting,
    match = function(session) return session.waiting end,
  },
  { name = "Idle", match = function() return true end },
}

---Sessions that you settled, in a list of their own.
---@type Naive.SessionSection
M.settled = { name = "Settled", folded = true }

local unmatched = { name = "Other" }

---Add a section before the one called `before`, or at the end. A section
---with the same name is replaced, so a module can load again.
---@param section Naive.SessionSection
---@param before? string
function M.add_section(section, before)
  for i, other in ipairs(M.sections) do
    if other.name == section.name then table.remove(M.sections, i) break end
  end
  for i, other in ipairs(M.sections) do
    if other.name == before then return table.insert(M.sections, i, section) end
  end
  table.insert(M.sections, section)
end

---What open sessions share a heading in the sidebar. Replace it to group
---them by something other than their project. Each computer has its own groups.
---@param session Naive.Session
---@return string key
---@return string label
function M.group(session)
  return projects.key(session), projects.label(session)
end

---The group of a session, with a key that no other computer shares.
---@param session Naive.Session
---@return string key
---@return string label
function M.located(session)
  local key, label = M.group(session)
  return session.host and session.host .. ":" .. key or key, label
end

---@class Naive.SessionGroup
---@field section Naive.SessionSection
---@field sessions Naive.Session[]

---@class Naive.ProjectGroup
---@field key string
---@field label string
---@field host? string Mounted computer that has it.
---@field folded boolean Until you fold or unfold it. Every project starts folded but the one on view.
---@field viewed boolean The sidebar is showing it: the current project, or the one you moved the view to.
---@field groups Naive.SessionGroup[] Sections that have sessions.
---@field sessions Naive.Session[] In the order of its sections.

local folds = {}

---A computer in the sidebar.
---@class Naive.HostGroup
---@field computer string|false False for the primary.
---@field label string
---@field projects Naive.ProjectGroup[]

---@param target Naive.SessionSection|Naive.ProjectGroup|Naive.HostGroup
local function fold_key(target)
  if target.computer ~= nil then return "host:" .. (target.computer or "") end
  return target.key and "project:" .. target.key or "section:" .. target.name
end

---@param target Naive.SessionSection|Naive.ProjectGroup|Naive.HostGroup
---@return boolean
function M.folded(target)
  local fold = folds[fold_key(target)]
  if fold == nil then return target.folded == true end
  return fold
end

---Fold or unfold a section, a project or a computer. Without a value, toggle it.
---@param target Naive.SessionSection|Naive.ProjectGroup|Naive.HostGroup
---@param fold? boolean
function M.fold(target, fold)
  if fold == nil then fold = not M.folded(target) end
  folds[fold_key(target)] = fold
end

---@param sessions Naive.Session[] Open sessions.
---@return Naive.SessionGroup[]
local function sectioned(sessions)
  local last = #M.sections + 1
  ---@type table<Naive.SessionId, Naive.Session>, table<Naive.SessionId, integer>
  local by_id, own = {}, {}
  for _, session in ipairs(sessions) do
    by_id[session.id], own[session.id] = session, last
    for i, section in ipairs(M.sections) do
      if section.match(session) then own[session.id] = i break end
    end
    session.section = M.sections[own[session.id]] or unmatched
  end
  ---@type table<Naive.SessionId, Naive.SessionId>, table<Naive.SessionId, integer>
  local roots, first = {}, {}
  for _, session in ipairs(sessions) do
    local root = session
    while root.parent and by_id[root.parent] do root = by_id[root.parent] end
    roots[session.id] = root.id
    first[root.id] = math.min(first[root.id] or last, own[session.id])
  end
  local lists = {}
  for _, session in ipairs(sessions) do
    local index = first[roots[session.id]]
    lists[index] = lists[index] or {}
    table.insert(lists[index], session)
  end
  local groups = {}
  for i = 1, last do
    if lists[i] then groups[#groups + 1] = { section = M.sections[i] or unmatched, sessions = nested(lists[i]) } end
  end
  return groups
end

---@class Naive.SessionOutline
---@field projects Naive.ProjectGroup[] Those with open sessions, by name. The ones here come before each mounted computer.
---@field rooted boolean The sidebar shows one project alone.
---@field root? Naive.ProjectGroup That project, while it has open sessions.
---@field settled Naive.Session[]
---@field done Naive.Session[] Sessions left out of the sidebar.

---@type string?
local viewing
local rooted = false

---Show one project alone. Without a key, go back to all of them.
---@param key? string
function M.root(key)
  rooted = key ~= nil
  if key then viewing = key end
end

local entered
naive.scope("session_view", { clear = true, role = "client" }):watch(naive.workspace.active_session, function(id)
  local session = id and naive.sessions.list({ id = id })[1]
  if not session then return end
  local key = M.located(session)
  if key ~= entered and viewing then
    viewing = nil
    naive.ui.redraw()
  end
  entered = key
end)

---What the sidebar shows, from the top.
---@param sessions Naive.Session[]
---@return Naive.SessionOutline
function M.outline(sessions)
  local current = viewing
  for _, session in ipairs(sessions) do
    if current then break end
    if session.active then current = M.located(session) end
  end
  local open, settled, done = M.split(sessions)
  ---@type table<string, Naive.ProjectGroup>, Naive.ProjectGroup[]
  local by_key, list = {}, {}
  for _, session in ipairs(open) do
    local key, label = M.located(session)
    if not by_key[key] then
      by_key[key] = {
        key = key, label = label, host = session.host, folded = key ~= current, viewed = key == current, groups = {}, sessions = {},
      }
      list[#list + 1] = by_key[key]
    end
    table.insert(by_key[key].sessions, session)
  end
  for _, project in ipairs(list) do
    project.groups, project.sessions = sectioned(project.sessions), {}
    for _, group in ipairs(project.groups) do
      table.move(group.sessions, 1, #group.sessions, #project.sessions + 1, project.sessions)
    end
  end
  table.sort(list, function(a, b)
    if a.host ~= b.host then return (a.host or "") < (b.host or "") end
    if a.label ~= b.label then return a.label < b.label end
    return a.key < b.key
  end)
  return { projects = list, rooted = rooted, root = rooted and by_key[current] or nil, settled = settled, done = done }
end

---The computers that the sidebar names, or nothing while all sessions are here.
---@param outline Naive.SessionOutline
---@return Naive.HostGroup[]?
function M.computers(outline)
  local groups, by_name = {}, {}
  local function add(name)
    local key = name or ""
    if not by_name[key] then
      by_name[key] = { computer = name or false, label = name or "This computer", projects = {} }
      groups[#groups + 1] = by_name[key]
    end
    return by_name[key]
  end
  for _, host in ipairs(naive.hosts.list()) do add(host.name) end
  for _, project in ipairs(outline.projects) do table.insert(add(project.host).projects, project) end
  if #groups < 2 then return end
  table.sort(groups, function(a, b) return (a.computer or "") < (b.computer or "") end)
  return groups
end

local outlines = setmetatable({}, { __mode = "k" })

---@param ctx Naive.Context
---@return Naive.SessionOutline
function M.sidebar_outline(ctx)
  local sessions = ctx.sessions
  if not outlines[sessions] then outlines[sessions] = M.outline(sessions) end
  return outlines[sessions]
end

---The sessions that the sidebar shows as rows, in its order. The current
---session is always one of them.
---@param outline Naive.SessionOutline
---@return Naive.Session[]
local function visible(outline)
  local rows, grouped = {}, M.computers(outline) ~= nil
  for _, project in ipairs(outline.projects) do
    local closed = M.folded(project) or grouped and M.folded({ computer = project.host or false })
    if outline.rooted then closed = project ~= outline.root end
    for _, group in ipairs(project.groups) do
      local folded = closed or M.folded(group.section)
      for _, session in ipairs(group.sessions) do
        if session.active or not folded then rows[#rows + 1] = session end
      end
    end
  end
  local folded = M.folded(M.settled)
  for _, session in ipairs(outline.settled) do
    if session.active or not folded then rows[#rows + 1] = session end
  end
  return rows
end

---Group open sessions by section across all projects in the picker.
---@param sessions Naive.Session[]
---@return Naive.Session[]
function M.ordered(sessions)
  local open, settled, done = M.split(sessions)
  ---@type Naive.Session[]
  local rows = {}
  local function append(list) table.move(list, 1, #list, #rows + 1, rows) end
  for _, group in ipairs(sectioned(open)) do append(group.sessions) end
  append(settled)
  append(done)
  return rows
end

function M.interrupt()
  if not naive.sessions.interrupt() then naive.notify("No interruptible turn in the current session") end
end

---The session under the cursor in the sidebar, or else the current one.
---@return Naive.Session?
local function target()
  local cursor = naive.ui.cursor()
  local win = cursor and naive.windows.current()
  local state = win and win.uri == "sessions://all" and win.state
  local browsing = cursor ~= nil and (cursor.list == "sessions" or cursor.list == "settled"
    or (state and (cursor.list == state.sessions or cursor.list == state.settled)))
  local session
  if not browsing then
    session = naive.sessions.list({ active = true })[1]
  else
    local at = naive.ui.document_state(cursor.list)
    local id = at and at.cursor and math.tointeger(tonumber(at.cursor.item))
    session = id and naive.sessions.list({ id = id })[1]
  end
  if session then return session end
  naive.notify(browsing and "Move to a session first" or "Open a session first")
end

function M.sync()
  local session = target()
  if not session then return end
  naive.sessions.sync(session.id, function(count, reason)
    if reason then return naive.notify(reason) end
    naive.notify(count == 0 and "Already up to date" or
      ("Synced %d turn%s"):format(count, count == 1 and "" or "s"))
  end)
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
  local outline = M.outline(naive.sessions.list())
  local rows = visible(outline)
  for i, other in ipairs(rows) do
    if other.id == session.id then
      local next = rows[i + 1] or rows[i - 1]
      if next then return naive.sessions.focus(next.id) end
    end
  end
  for _, project in ipairs(outline.projects) do
    for _, other in ipairs(project.sessions) do
      if other.id ~= session.id then return naive.sessions.focus(other.id) end
    end
  end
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
    preset = "select", header = "Delete session", prompt = title, action = "choose",
    format_item = function(choice)
      return choice, choice == "Delete session" and (kept or "Its draft is lost") or nil
    end,
  }, function(choice)
    if choice ~= "Delete session" then return end
    local current = naive.sessions.list({ id = session.id })[1]
    if current then
      if in_progress(current, "deleting") then return end
      naive.sessions.delete(current.id)
      naive.notify("Deleted · " .. naive.str.truncate(title, 40))
      return leave(current)
    end
  end)
end

---@param step 1|-1
local function cycle(step)
  local sessions = visible(M.outline(naive.sessions.list()))
  if #sessions < 2 then return end
  for i, session in ipairs(sessions) do
    if session.active then
      return naive.sessions.focus(sessions[(i - 1 + step) % #sessions + 1].id)
    end
  end
end

function M.next() cycle(1) end
function M.previous() cycle(-1) end

---@param session Naive.Session
local function has_request(session)
  if require("naive.checkouts").pending(session) then return true end
  for _, item in ipairs(session.requests or {}) do
    if not item.responding then return true end
  end
  return not session.finished and conversation.status(session) == "needs_input"
end

---@param step 1|-1
local function cycle_requests(step)
  local waiting = {}
  for _, session in ipairs(M.ordered(naive.sessions.list())) do
    if has_request(session) then waiting[#waiting + 1] = session end
  end
  if #waiting == 0 then return naive.notify("No pending requests") end
  for i, session in ipairs(waiting) do
    if session.active then
      if #waiting == 1 then return require("naive.pickers").requests() end
      return naive.sessions.focus(waiting[(i - 1 + step) % #waiting + 1].id)
    end
  end
  naive.sessions.focus(waiting[step > 0 and 1 or #waiting].id)
end

function M.next_request() cycle_requests(1) end
function M.previous_request() cycle_requests(-1) end

---@param step 1|-1
local function view(step)
  local list = M.outline(naive.sessions.list()).projects
  if #list == 0 then return end
  local at = step > 0 and 0 or 1
  for i, project in ipairs(list) do
    if project.viewed then at = i break end
  end
  local project = list[(at - 1 + step) % #list + 1]
  viewing = project.key
  folds[fold_key({ computer = project.host or false })] = nil
  for key in pairs(folds) do
    if key:sub(1, 8) == "project:" then folds[key] = nil end
  end
end

function M.next_project() view(1) end
function M.previous_project() view(-1) end

return M
