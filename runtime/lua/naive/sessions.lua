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

local function flatten_tree(roots, children)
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
  return flatten_tree(roots, children)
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
---@field mark? Naive.Span Right-aligned on the second line, before the detail.
---@field detail? string Short text on the right of the second line.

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

---Whether a session is blocked on human input, an error or a failed send.
---@param session Naive.Session
---@return boolean
function M.blocked(session)
  if session.send_failed then return true end
  if conversation.status(session) == "needs_input" then return not session.finished end
  if session.status == "error" then return not session.finished or session.unread == true end
  return false
end

---@param session Naive.Session
---@return boolean
local function running(session)
  return busy[session.status] or session.waiting == true
end

---Sessions currently running or waiting in the background.
---@type Naive.SessionSection
M.working = { name = "Working", folded = false }

---Read idle sessions folded past `older_limit`.
---@type Naive.SessionSection
M.older = { name = "Older", folded = true }

---Maximum read idle root families shown before folding the rest into `Older`.
---@type integer
M.older_limit = 12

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
local displayed = setmetatable({}, { __mode = "k" })

---Drop the focused sidebar's frozen order so the next frame re-sorts immediately.
function M.unfreeze()
  for owner in pairs(displayed) do displayed[owner] = nil end
end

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
  M.unfreeze()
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
  viewing = key
  M.unfreeze()
end

local entered
naive.scope("session_view", { clear = true, role = "client" }):watch(naive.workspace.active_session, function(id)
  local session = id and naive.sessions.list({ id = id })[1]
  if not session then return end
  local key = M.located(session)
  if key ~= entered and viewing and key ~= viewing then
    rooted, viewing = false, nil
    M.unfreeze()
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

---@class Naive.SidebarFilter
---@field key string
---@field label string
---@field host? string
---@field root string
---@field count integer
---@field latest integer
---@field max_id integer

---@class Naive.SidebarSection
---@field id string
---@field label? string
---@field style? string
---@field target? Naive.SessionSection
---@field sessions Naive.Session[]

---@class Naive.SidebarPlan
---@field filter? Naive.SidebarFilter
---@field projects Naive.SidebarFilter[] Open projects sorted by recent activity.
---@field sections Naive.SidebarSection[]
---@field open integer Open sessions in the current view.
---@field total integer Total open sessions across every project.
---@field settled Naive.Session[]
---@field done Naive.Session[] Sessions left out of the sidebar.

---@param sessions Naive.Session[] Already ordered by `nested`.
---@return table[] families
local function families(sessions)
  local by_id = {}
  for _, session in ipairs(sessions) do by_id[session.id] = session end
  local by_root, list = {}, {}
  for _, session in ipairs(sessions) do
    local root = session
    while root.parent and by_id[root.parent] do root = by_id[root.parent] end
    local family = by_root[root.id]
    if not family then
      family = {
        root = root.id,
        sessions = {},
        updated_at = session.updated_at or 0,
        visited = session.visited or 0,
        max_id = session.id,
        blocked = false,
        working = false,
        unread = false,
        active = false,
      }
      by_root[root.id] = family
      list[#list + 1] = family
    end
    family.sessions[#family.sessions + 1] = session
    local updated = session.updated_at or 0
    if updated > family.updated_at then family.updated_at = updated end
    local visited = session.visited or 0
    if visited > family.visited then family.visited = visited end
    if session.id > family.max_id then family.max_id = session.id end
    if M.blocked(session) then family.blocked = true end
    if running(session) then family.working = true end
    if session.unread and not session.waiting then family.unread = true end
    if session.active then family.active = true end
  end
  return list
end

local function by_family_activity(a, b)
  if a.updated_at ~= b.updated_at then return a.updated_at > b.updated_at end
  return a.max_id > b.max_id
end

local function by_family_visited(a, b)
  if a.active ~= b.active then return not a.active end
  if a.visited ~= b.visited then return a.visited > b.visited end
  if a.updated_at ~= b.updated_at then return a.updated_at > b.updated_at end
  return a.max_id > b.max_id
end

local function flatten_families(list)
  local result = {}
  for _, family in ipairs(list) do
    table.move(family.sessions, 1, #family.sessions, #result + 1, result)
  end
  return result
end

---Arrange sessions for the default sidebar: blocked first, then ready by last
---turn activity (folding excess read idle rows into `Older`), then `Working`
---and `Settled`. Replace this function to customize the sidebar and `[s`/`]s`.
---@param sessions Naive.Session[]
---@return Naive.SidebarPlan
function M.arrange(sessions)
  local open, settled, done = M.split(sessions)
  ---@type table<string, Naive.SidebarFilter>, Naive.SidebarFilter[]
  local by_key, project_list = {}, {}
  for _, session in ipairs(open) do
    local key, label = M.located(session)
    local project = by_key[key]
    if not project then
      project = {
        key = key, label = label, host = session.host, root = session.root,
        count = 0, latest = session.updated_at or 0, max_id = session.id,
      }
      by_key[key] = project
      project_list[#project_list + 1] = project
    end
    project.count = project.count + 1
    local updated = session.updated_at or 0
    if updated > project.latest or (updated == project.latest and session.id > project.max_id) then
      project.latest = updated
      project.max_id = session.id
    end
  end
  table.sort(project_list, function(a, b)
    if a.latest ~= b.latest then return a.latest > b.latest end
    return a.max_id > b.max_id
  end)

  local filter = rooted and viewing and by_key[viewing] or nil
  if rooted and not filter then
    rooted, viewing = false, nil
  end
  local scoped = open
  if filter then
    scoped = {}
    for _, session in ipairs(open) do
      if M.located(session) == filter.key then scoped[#scoped + 1] = session end
    end
  end

  local blocked, ready, working = {}, {}, {}
  for _, family in ipairs(families(scoped)) do
    if family.blocked then
      blocked[#blocked + 1] = family
    elseif family.working then
      working[#working + 1] = family
    else
      ready[#ready + 1] = family
    end
  end
  table.sort(blocked, by_family_activity)
  table.sort(ready, by_family_activity)
  table.sort(working, by_family_activity)

  local inbox, older = {}, {}
  for _, family in ipairs(blocked) do inbox[#inbox + 1] = family end
  local idle_seen = 0
  local limit = M.older_limit or 12
  for _, family in ipairs(ready) do
    if family.active or family.unread or idle_seen < limit then
      inbox[#inbox + 1] = family
      if not family.active and not family.unread then idle_seen = idle_seen + 1 end
    else
      older[#older + 1] = family
    end
  end

  ---@type Naive.SidebarSection[]
  local sections = {}
  if #inbox > 0 then
    sections[#sections + 1] = { id = "inbox", sessions = flatten_families(inbox) }
  end
  if #older > 0 then
    sections[#sections + 1] = {
      id = "older", label = M.older.name, style = "muted", target = M.older, sessions = flatten_families(older),
    }
  end
  if #working > 0 then
    sections[#sections + 1] = {
      id = "working", label = M.working.name, style = "muted", target = M.working, sessions = flatten_families(working),
    }
  end

  return {
    filter = filter,
    projects = project_list,
    sections = sections,
    open = #scoped,
    total = #open,
    settled = settled,
    done = done,
  }
end

---@param previous Naive.SidebarPlan?
---@param plan Naive.SidebarPlan
---@return Naive.SidebarPlan
local function apply_freeze(previous, plan)
  if not previous or previous == plan then return plan end
  if (previous.filter and previous.filter.key) ~= (plan.filter and plan.filter.key) then return plan end

  local live, membership = {}, {}
  for _, section in ipairs(plan.sections) do
    for _, session in ipairs(section.sessions) do
      live[session.id], membership[session.id] = session, section
    end
  end

  local sections, by_id, children = {}, {}, {}
  local function place(section, id)
    local session = live[id]
    if not session then return end
    live[id] = nil
    local parent = session.parent
    if parent and membership[parent] == membership[id] then
      local siblings = children[parent] or {}
      siblings[#siblings + 1] = session
      children[parent] = siblings
      return
    end
    local target = by_id[section.id]
    if not target then
      target = {
        id = section.id, label = section.label, style = section.style, target = section.target, sessions = {},
      }
      sections[#sections + 1] = target
      by_id[section.id] = target
    end
    target.sessions[#target.sessions + 1] = session
  end

  for _, section in ipairs(previous.sections) do
    for _, old in ipairs(section.sessions) do place(section, old.id) end
  end
  for _, section in ipairs(plan.sections) do
    for _, session in ipairs(section.sessions) do place(section, session.id) end
  end

  if next(children) then
    for _, section in ipairs(sections) do
      section.sessions = flatten_tree(section.sessions, children)
    end
  end

  return {
    filter = plan.filter,
    projects = plan.projects,
    sections = sections,
    open = plan.open,
    total = plan.total,
    settled = plan.settled,
    done = plan.done,
  }
end

local plans = setmetatable({}, { __mode = "k" })

---@param ctx Naive.Context
---@return Naive.SidebarPlan
function M.arranged(ctx)
  local sessions = ctx.sessions
  local plan = plans[sessions]
  if not plan then
    plan = M.arrange(sessions)
    plans[sessions] = plan
  end
  local win = ctx.window
  local owner = win and win.state or M
  local reader = win and win:key("sessions") or "sessions"
  local state = naive.ui.document_state(reader)
  if state and state.focused then plan = apply_freeze(displayed[owner], plan) end
  displayed[owner] = plan
  return plan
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
---@param plan Naive.SidebarPlan
---@return Naive.Session[]
local function visible(plan)
  local rows = {}
  for _, section in ipairs(plan.sections) do
    local folded = section.target and M.folded(section.target)
    for _, session in ipairs(section.sessions) do
      if session.active or not folded then rows[#rows + 1] = session end
    end
  end
  local folded = M.folded(M.settled)
  for _, session in ipairs(plan.settled) do
    if session.active or not folded then rows[#rows + 1] = session end
  end
  return rows
end

---Order sessions for the session picker: blocked first, then recent activity,
---then settled and hidden subagents.
---@param sessions Naive.Session[]
---@return Naive.Session[]
function M.ordered(sessions)
  local open, settled, done = M.split(sessions)
  local blocked, ready, working = {}, {}, {}
  for _, family in ipairs(families(open)) do
    if family.blocked then
      blocked[#blocked + 1] = family
    elseif family.working then
      working[#working + 1] = family
    else
      ready[#ready + 1] = family
    end
  end
  table.sort(blocked, by_family_activity)
  table.sort(ready, by_family_activity)
  table.sort(working, by_family_activity)
  ---@type Naive.Session[]
  local rows = {}
  local function append(list) table.move(list, 1, #list, #rows + 1, rows) end
  append(flatten_families(blocked))
  append(flatten_families(ready))
  append(flatten_families(working))
  append(settled)
  append(done)
  return rows
end

---Order sessions by most recently visited for `<leader><leader>`, placing the
---current session last among open ones so Enter jumps to the previous session.
---@param sessions Naive.Session[]
---@return Naive.Session[]
function M.recent(sessions)
  local open, settled, done = M.split(sessions)
  local list = families(open)
  table.sort(list, by_family_visited)
  local settled_list = families(settled)
  table.sort(settled_list, by_family_visited)
  ---@type Naive.Session[]
  local rows = {}
  local function append(items) table.move(items, 1, #items, #rows + 1, rows) end
  append(flatten_families(list))
  append(flatten_families(settled_list))
  append(done)
  return rows
end

function M.interrupt()
  if not naive.sessions.interrupt() then naive.notify("No interruptible turn in the current session") end
end

local function focused_sidebar()
  local cursor = naive.ui.cursor()
  if not cursor then return end
  if cursor.list == "sessions" then return cursor.list, M end
  if cursor.list == "settled" then return cursor.list end
  local win = naive.windows.current()
  local state = win and win.uri == "sessions://all" and win.state
  if state and cursor.list == state.sessions then return cursor.list, state end
  if state and cursor.list == state.settled then return cursor.list end
end

---The session under the cursor in the sidebar, or else the current one.
---@return Naive.Session?
local function target()
  local browsing = focused_sidebar()
  local session
  if not browsing then
    session = naive.sessions.list({ active = true })[1]
  else
    local at = naive.ui.document_state(browsing)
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
  local all = naive.sessions.list()
  local plan = M.arrange(all)
  local rows = visible(plan)
  for i, other in ipairs(rows) do
    if other.id == session.id then
      local next = rows[i + 1] or rows[i - 1]
      if next then return naive.sessions.focus(next.id) end
    end
  end
  for _, section in ipairs(plan.sections) do
    for _, other in ipairs(section.sessions) do
      if other.id ~= session.id then return naive.sessions.focus(other.id) end
    end
  end
  for _, other in ipairs((M.split(all))) do
    if other.id ~= session.id then return naive.sessions.focus(other.id) end
  end
end

---Settle a session, or reopen it if it already is.
function M.settle()
  local session = target()
  if not session then return end
  local title = naive.str.truncate(conversation.title(session), 40)
  if session.stage == "settled" then
    M.unfreeze()
    naive.sessions.set_stage(session.id)
    return naive.notify("Reopened · " .. title)
  end
  if in_progress(session, "settling") then return end
  M.unfreeze()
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
      M.unfreeze()
      naive.sessions.delete(current.id)
      naive.notify("Deleted · " .. naive.str.truncate(title, 40))
      return leave(current)
    end
  end)
end

---@param step 1|-1
local function cycle(step)
  local plan = M.arrange(naive.sessions.list())
  local _, owner = focused_sidebar()
  if owner then plan = apply_freeze(displayed[owner], plan) end
  local sessions = visible(plan)
  if #sessions == 0 then return end
  local index = step > 0 and 1 or #sessions
  for i, session in ipairs(sessions) do
    if session.active then
      if #sessions < 2 then return end
      index = (i - 1 + step) % #sessions + 1
      break
    end
  end
  if owner then displayed[owner] = nil end
  return naive.sessions.focus(sessions[index].id)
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
      if #waiting == 1 then return require("naive.pickers.requests")() end
      return naive.sessions.focus(waiting[(i - 1 + step) % #waiting + 1].id)
    end
  end
  naive.sessions.focus(waiting[step > 0 and 1 or #waiting].id)
end

function M.next_request() cycle_requests(1) end
function M.previous_request() cycle_requests(-1) end

---@param step 1|-1
local function view(step)
  local sessions = naive.sessions.list()
  local plan = M.arrange(sessions)
  local list = plan.projects
  if #list == 0 then return end
  local current = plan.filter and plan.filter.key
  if not current then
    for _, session in ipairs(sessions) do
      if session.active then current = M.located(session) break end
    end
  end
  local at = step > 0 and 0 or 1
  for i, project in ipairs(list) do
    if project.key == current then at = i break end
  end
  local project = list[(at - 1 + step) % #list + 1]
  M.root(project.key)
end

function M.next_project() view(1) end
function M.previous_project() view(-1) end

return M
