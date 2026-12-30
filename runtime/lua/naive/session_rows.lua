local ui = require("naive.ui")
local conversation = require("naive.conversation")
local organize = require("naive.sessions")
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
---@param sessions Naive.Session[]
---@param left Naive.Span[]
---@param right Naive.Span[]
---@return Naive.Span[] right
local function decorate(session, sessions, left, right)
  if not next(organize.decorators) then return right end
  local names, details = {}, {}
  for name in pairs(organize.decorators) do names[#names + 1] = name end
  table.sort(names)
  for _, name in ipairs(names) do
    local extra = organize.decorators[name](session, sessions)
    if extra and extra.mark then table.move({ extra.mark, ui.span(" ") }, 1, 2, #left + 1, left) end
    if extra and extra.detail then
      details[#details + 1] = ui.span((#details > 0 and "  " or "") .. extra.detail, "sidebar.detail")
    end
  end
  if #details == 0 then return right end
  if #right > 0 then details[#details] = ui.span(details[#details].text .. "  ", "sidebar.detail") end
  return table.move(right, 1, #right, #details + 1, details)
end

---@class Naive.SessionRow: Naive.RowsRow
---@field project? string Key of the project that it belongs to.
---@field first? string Row that takes the cursor when the project of this heading shows alone.

---The row of a session. Its ID is the session's as a string.
---@param session Naive.Session
---@param opts? {indent?: string, right?: Naive.Span[], sessions?: Naive.Session[]} Pass every session to add what plugins show.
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
  if opts.sessions then right = decorate(session, opts.sessions, prefix, right) end
  local title = conversation.title(session)
  return {
    id = tostring(session.id), copy = title,
    prefix = prefix, right = right,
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

---Go back to every project, on the one that was alone.
---@param ctx table
---@param view Naive.RowsView
function M.leave_root(ctx, view)
  local rows = view.rows
  if not rows.rooted then return end
  organize.root()
  if rows.root then view:jump(ctx, "project:" .. rows.root) end
end

local insert = { "<Cmd>prompt.insert<CR>", desc = "Write a prompt" }
local keys = {
  sessions = {
    i = insert,
    d = { organize.settle, desc = "Settle session" },
    D = { organize.delete, desc = "Delete session" },
    ["."] = { function(row, ctx, view)
      if view.rows.rooted or not row or not row.project then return end
      organize.root(row.project)
      if row.first then view:jump(ctx, row.first) end
    end, desc = "Show this project alone" },
    ["-"] = { function(_, ctx, view) M.leave_root(ctx, view) end, desc = "Show every project" },
  },
  settled = {
    i = insert,
    d = { organize.settle, desc = "Reopen session" },
    D = { organize.delete, desc = "Delete session" },
  },
}

---Create the lists of a resource. Call it outside of rendering.
---@param resource Naive.WindowResource
function M.attach(resource)
  for key, maps in pairs(keys) do lists.view(resource, key, maps):map() end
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
