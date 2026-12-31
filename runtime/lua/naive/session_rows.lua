local ui = require("naive.ui")
local conversation = require("naive.conversation")
local organize = require("naive.sessions")
local pickers = require("naive.pickers")
local projects = require("naive.projects")
local lists = require("naive.ui.rows")

local M = {}

---A heading that folds the rows below it.
---@param id string
---@param target Naive.SessionSection|Naive.ProjectGroup|Naive.HostGroup
---@param label Naive.Span
---@param count integer
---@param opts? {indent?: string, right?: Naive.Span[], copy?: string} `right` shows while it is folded.
---@return Naive.RowsRow
function M.heading(id, target, label, count, opts)
  opts = opts or {}
  local folded = organize.folded(target)
  return {
    id = id,
    prefix = { ui.span((opts.indent or "") .. (folded and "▸ " or "▾ "), "muted") },
    text = { label },
    trail = { ui.span("  " .. count, "muted") },
    right = folded and opts.right or nil,
    copy = opts.copy,
    on_activate = function() organize.fold(target) end,
  }
end

---@param session Naive.Session
---@param duplicate_label? boolean
---@param label? string Full project label for a subtitle. Omit for a compact tag.
---@return Naive.Span
function M.project_tag(session, duplicate_label, label)
  local name = label or select(2, organize.group(session))
  local text = session.host and duplicate_label and ("@" .. session.host) or name
  local span = ui.span(label and text or naive.str.truncate(text, 8), session.host and "special" or "muted")
  span.priority = 2
  return span
end

local function checkout(session, branches)
  if projects.key(session) == "" then return "No project" end
  if session.ready == false then return session.setup_step or "Pending setup" end
  local path = session.cwd
  local dir = path
  while branches and dir do
    local branch = branches[dir]
    if branch then return branch end
    if branch == false or dir == "/" then break end
    dir = dir:match("^(.*)/[^/]*$")
    if dir == "" then dir = "/" end
  end
  if path and path ~= session.root then return path:match("([^/]+)/?$") or path end
  return "Project root"
end

---@param session Naive.Session
---@param sessions Naive.Session[]
---@param right Naive.Span[]
---@return Naive.Span[] right
local function decorate(session, sessions, right)
  if not next(organize.decorators) then return right end
  local names, details = {}, {}
  local function append(span, gap)
    if #details > 0 then
      local copy = {}
      for k, v in pairs(span) do copy[k] = v end
      local field = copy.display and "display" or "text"
      copy[field] = gap .. copy[field]
      span = copy
    end
    details[#details + 1] = span
  end
  for name in pairs(organize.decorators) do names[#names + 1] = name end
  table.sort(names)
  for _, name in ipairs(names) do
    local extra = organize.decorators[name](session, sessions)
    if extra then
      if extra.mark then append(extra.mark, "  ") end
      if extra.detail then append(ui.span(extra.detail, "sidebar.detail"), extra.mark and " " or "  ") end
    end
  end
  if #details == 0 then return right end
  if #right > 0 then append(right[1], "  ") end
  return table.move(right, 2, #right, #details + 1, details)
end

---@class Naive.SessionRow: Naive.RowsRow
---@field project? string Key of the project that it belongs to.
---@field first? string Row that takes the cursor when the project of this heading shows alone.

---The row of a session. Its ID is the session's as a string.
---@param session Naive.Session
---@param opts? {indent?: string, right?: Naive.Span[], project_labels?: table<string, boolean>, branches?: table<string, string|false>, sessions?: Naive.Session[]} Pass every session to add what plugins show. Map worktree roots to branch names or false for detached worktrees.
---@return Naive.SessionRow
function M.session(session, opts)
  opts = opts or {}
  local settled = session.stage == "settled"
  local icon = conversation.icon(session)
  local nesting = session.parent and string.rep("  ", math.min(3, session.depth or 0)) .. "↳ " or ""
  local prefix = {
    ui.span(session.active and "› " or "  ", "accent"),
    ui.span((opts.indent or "") .. nesting, "muted"),
    settled and ui.span(icon.text, "muted") or icon, ui.span(" "),
  }
  local right = opts.right or {}
  if opts.sessions then right = decorate(session, opts.sessions, right) end
  local key, label = organize.located(session)
  local subtitle
  if opts.project_labels then
    subtitle = { M.project_tag(session, opts.project_labels[label], label) }
  else
    subtitle = { ui.span(checkout(session, opts.branches), "muted") }
  end
  local title = conversation.title(session)
  return {
    id = tostring(session.id), copy = title,
    prefix = prefix, right = right, project = key, subtitle = subtitle, subtitle_indent = 4,
    text = { ui.span(title, session.active and "sidebar.active" or settled and "muted" or "text") },
    background = session.active and "sidebar.current" or nil,
    on_activate = function() naive.sessions.focus(session.id) end,
  }
end

local shared = naive.on_client(function()
  return naive.resources.create {
    title = "Sessions",
    render = function(win) return ui.document { key = "body", buffer = win.primary } end,
  }
end)

---Go back to every project.
---@param ctx? table
---@param view? Naive.RowsView
function M.leave_root(ctx, view)
  local filter = (view and view.rows.filter) or (view and view.rows.rooted)
  if not filter then
    filter = organize.arrange(naive.sessions.list()).filter
  end
  if not filter then return end
  organize.root()
  if ctx and view and view.rows.root then view:jump(ctx, "project:" .. view.rows.root) end
end

---Choose a project to filter the sidebar, or return to every project.
function M.pick_project()
  local plan = organize.arrange(naive.sessions.list())
  if #plan.projects == 0 then return naive.notify("No open projects") end
  local items = {}
  if plan.filter then
    items[#items + 1] = { all = true, label = "All projects", count = plan.total }
  end
  for _, project in ipairs(plan.projects) do
    items[#items + 1] = project
  end
  naive.ui.select(items, {
    preset = #items <= 6 and "select" or "dropdown",
    header = "Filter sidebar",
    prompt = "Project",
    action = "filter",
    start_on_marked = true,
    format_item = function(item)
      local count = ("%d session%s"):format(item.count, item.count == 1 and "" or "s")
      if item.all then return item.label, count, false end
      return projects.on(item.label, item.host), count, plan.filter and plan.filter.key == item.key or false
    end,
  }, function(item)
    if not item then return end
    if item.all then return organize.root() end
    organize.root(item.key)
  end)
end

---@param resource Naive.WindowResource
---@param ctx table
local function toggle_settled(resource, ctx, in_settled)
  if in_settled then
    organize.fold(organize.settled, true)
    naive.panels.focus("up")
    return
  end
  local settled = organize.arrange(naive.sessions.list()).settled
  if #settled == 0 then return naive.notify("No settled sessions") end
  organize.fold(organize.settled, false)
  local target_view = lists.view(resource, "settled")
  local settled_key = ctx.key == "sessions" and "settled" or ctx.key:gsub(":sessions$", ":settled")
  target_view:jump({ key = settled_key }, tostring(settled[1].id))
  naive.panels.focus("down")
end

---@param view Naive.RowsView
local function new_in_scope(view)
  local filter = view and view.rows.filter
  if filter then
    return pickers.new_session(nil, nil, filter.root, filter.host)
  end
  return pickers.new_session()
end

local insert = { "<Cmd>prompt.insert<CR>", desc = "Write a prompt" }

---@param resource Naive.WindowResource
local function bindings(resource)
  return {
    sessions = {
      i = insert,
      d = { organize.settle, desc = "Settle session" },
      D = { organize.delete, desc = "Delete session" },
      s = { function(_, ctx) toggle_settled(resource, ctx, false) end, desc = "Show settled sessions" },
      p = { function() M.pick_project() end, desc = "Filter by project" },
      a = { function(_, _, view) new_in_scope(view) end, desc = "New session" },
      ["."] = { function(row, ctx, view)
        if not row or not row.project then return end
        if view.rows.filter and view.rows.filter.key == row.project then return end
        organize.root(row.project)
        if row.first then view:jump(ctx, row.first) end
      end, desc = "Show this project alone" },
      ["-"] = { function(_, ctx, view) M.leave_root(ctx, view) end, desc = "Show every project" },
    },
    settled = {
      i = insert,
      d = { organize.settle, desc = "Reopen session" },
      D = { organize.delete, desc = "Delete session" },
      s = { function(_, ctx) toggle_settled(resource, ctx, true) end, desc = "Hide settled sessions" },
      p = { function() M.pick_project() end, desc = "Filter by project" },
      ["-"] = { function(_, ctx, view) M.leave_root(ctx, view) end, desc = "Show every project" },
    },
  }
end

---Create the lists of a resource. Call it outside of rendering.
---@param resource Naive.WindowResource
function M.attach(resource)
  for key, maps in pairs(bindings(resource)) do lists.view(resource, key, maps):map() end
end

if shared then M.attach(shared) end

---Preload the session under the cursor so that opening it shows its history at once.
---@param item? string
local function preload(item)
  local id = math.tointeger(tonumber(item))
  naive.sessions.prefetch(id and naive.sessions.list({ id = id })[1] and id or nil)
end

---Mount a list of sessions in the workspace, or in the window of the context.
---@param ctx Naive.Context|{window?: Naive.ResourceView}
---@param key "sessions"|"settled"
---@param rows Naive.SessionRow[]
---@param opts Naive.DocumentMount
---@return Naive.Node document
---@return string reader Its key for `ui.document_state`.
function M.mount(ctx, key, rows, opts)
  local win = ctx.window
  local view = lists.view(win and win.resource or shared, key)
  opts.key, opts.reader = key, win and win:key(key) or key
  opts.home, opts.cursorline = ctx.active and tostring(ctx.active), "sidebar.selected"
  opts.on_move = preload
  local reader = opts.reader
  return view:document(rows, opts), reader
end

return M
