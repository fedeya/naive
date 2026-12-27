local ui = require("naive.ui")
local pickers = require("naive.pickers")
local github = require("naive.github")
local schedules = require("naive.schedules")
local organize = require("naive.sessions")
local projects = require("naive.projects")
local rows = require("naive.session_rows")

---@param session Naive.Session
---@return Naive.Span[]
local function details(session)
  local spans = {}
  for _, entry in ipairs(github.pull_requests(session)) do
    if entry.state == "open" or entry.state == "linked" then
      spans[#spans + 1] = ui.span((#spans > 0 and " " or "") .. "#" .. entry.number .. (entry.conflicting and "!" or ""),
        entry.conflicting and "warning" or "sidebar.detail")
    end
  end
  local waits = schedules.label(session)
  if waits ~= "" then spans[#spans + 1] = ui.span((#spans > 0 and "  " or "") .. waits, "sidebar.detail") end
  return spans
end

---@param projects Naive.ProjectGroup[]
---@return Naive.Span[]
local function marks(projects)
  local counts = {}
  for _, project in ipairs(projects) do
    for _, session in ipairs(project.sessions) do
      if session.section.mark then counts[session.section] = (counts[session.section] or 0) + 1 end
    end
  end
  local spans = {}
  for _, section in ipairs(organize.sections) do
    if counts[section] then
      spans[#spans + 1] = ui.span((#spans > 0 and "  " or "") .. section.mark.text .. " " .. counts[section], section.mark.style)
    end
  end
  return spans
end

---@param project Naive.ProjectGroup
---@param group {section: Naive.SessionSection}
---@return string
local function section_id(project, group)
  return ("section:%s:%s"):format(project.key, group.section.name)
end

---@param list Naive.SessionRow[]
---@param project Naive.ProjectGroup
---@param closed boolean
---@param indent string
---@param sessions Naive.Session[]
local function append(list, project, closed, indent, sessions)
  for _, group in ipairs(project.groups) do
    local folded = closed or organize.folded(group.section)
    if not closed then
      local count = 0
      for _, session in ipairs(group.sessions) do
        if session.section == group.section then count = count + 1 end
      end
      local row = rows.heading(section_id(project, group), group.section,
        ui.span(group.section.name, "muted"), count, { indent = indent })
      row.project = project.key
      list[#list + 1] = row
    end
    for _, session in ipairs(group.sessions) do
      if session.active or not folded then
        local row = rows.session(session, { indent = indent, right = details(session), sessions = sessions })
        row.project = project.key
        list[#list + 1] = row
      end
    end
  end
end

---@param ctx Naive.Context
---@param outline Naive.SessionOutline
---@return Naive.SessionRow[]
---@return integer open
local function rooted(ctx, outline)
  local root, others = outline.root, {}
  local list = { rooted = true, root = root and root.key }
  if root then append(list, root, false, "", ctx.sessions) end
  for _, project in ipairs(outline.projects) do
    if project ~= root then others[#others + 1] = project end
  end
  if #others > 0 or not root then
    list[#list + 1] = {
      id = "up", prefix = { ui.span("‹ ", "muted") }, text = { ui.span("Projects", "muted") },
      trail = { ui.span("  " .. #others, "muted") }, right = marks(others),
      on_activate = rows.leave_root,
    }
  end
  for _, project in ipairs(others) do append(list, project, true, "", ctx.sessions) end
  return list, root and #root.sessions or 0
end

---@param ctx Naive.Context
---@param outline Naive.SessionOutline
---@return Naive.SessionRow[]
---@return integer open
local function everything(ctx, outline)
  local list, open = {}, 0
  for _, host in ipairs(organize.computers(outline) or { { projects = outline.projects } }) do
    local hidden = false
    if host.label then
      local count = 0
      for _, project in ipairs(host.projects) do count = count + #project.sessions end
      list[#list + 1] = rows.heading("host:" .. (host.computer or ""), host,
        ui.span(host.label, "special", true), count, { right = marks(host.projects), copy = host.label })
      hidden = organize.folded(host)
    end
    for _, project in ipairs(host.projects) do
      open = open + #project.sessions
      if not hidden then
        local row = rows.heading("project:" .. project.key, project, ui.span(project.label, "text", true),
          #project.sessions, { right = marks({ project }), copy = project.label })
        row.project = project.key
        row.first = project.groups[1] and section_id(project, project.groups[1])
        list[#list + 1] = row
      end
      append(list, project, hidden or organize.folded(project), "  ", ctx.sessions)
    end
  end
  return list, open
end

---@param ctx Naive.Context
---@return Naive.Node
return function(ctx)
  local outline = organize.sidebar_outline(ctx)
  local root = outline.root
  local list, open = (outline.rooted and rooted or everything)(ctx, outline)
  local document, reader = rows.mount(ctx, "sessions", list, { title = "Sessions" })
  local heading = ("  %s  %d"):format(root and projects.on(root.label, root.host) or "Sessions", open)
  local button = ui.span(" + ", "info")
  button.on_click = pickers.new_session
  return ui.column {
    ui.row {
      ui.text(function()
        local state = ui.document_state(reader)
        return { { ui.span(heading, state and state.focused and "normal" or "text", true), background = "panel" } }
      end, { dim_with = reader }),
      ui.text({ { button, background = "panel" } }, { width = 3, dim_with = reader }),
      height = 1,
    },
    document,
  }
end
