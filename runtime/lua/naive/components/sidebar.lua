local ui = require("naive.ui")
local conversation = require("naive.conversation")
local pickers = require("naive.pickers")
local github = require("naive.github")
local schedules = require("naive.schedules")
local organize = require("naive.sessions")
local projects = require("naive.projects")
local rows = require("naive.session_rows")

---A project and the sessions that are open in it.
---@class Naive.SidebarProject
---@field id string
---@field kind "project"
---@field group Naive.ProjectGroup

---A computer with its projects, once another one is mounted.
---@class Naive.SidebarHost
---@field id string
---@field kind "host"
---@field host Naive.HostGroup

---A section of a project.
---@class Naive.SidebarSection
---@field id string
---@field kind "section"
---@field key string Of its project.
---@field section Naive.SessionSection
---@field count integer

---The way back from one project to all of them.
---@class Naive.SidebarUp
---@field id string
---@field kind "up"
---@field up Naive.ProjectGroup[] The other projects.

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

---@param rooted boolean
---@param sessions Naive.Session[]
---@return fun(item: Naive.Session|Naive.SidebarSection|Naive.SidebarProject|Naive.SidebarHost|Naive.SidebarUp, state: Naive.RowState): Naive.ListRows
local function renderer(rooted, sessions)
  local indent = rooted and "" or "  "
  return function(item, state)
    if item.kind == "up" then
      local style = state.selected and "accent" or "muted"
      return {
        background = rows.background(state),
        rows.line({ ui.span("‹ ", style) }, ui.span("Projects  " .. #item.up, style), marks(item.up), state.width),
      }
    end
    if item.kind == "host" then
      local count = 0
      for _, project in ipairs(item.host.projects) do count = count + #project.sessions end
      local label = ui.span(item.host.label, state.selected and "accent" or "special", true)
      return rows.heading(item.host, label, count, state, { right = marks(item.host.projects) })
    end
    if item.kind == "project" then
      local label = ui.span(item.group.label, state.selected and "accent" or "text", true)
      return rows.heading(item.group, label, #item.group.sessions, state, { right = marks({ item.group }) })
    end
    if item.kind == "section" then
      local label = ui.span(item.section.name, state.selected and "accent" or "muted")
      return rows.heading(item.section, label, item.count, state, { indent = indent })
    end
    return rows.session(item, state, { indent = indent, right = details(item), sessions = sessions })
  end
end

---@param items table[]
---@param project Naive.ProjectGroup
---@param closed boolean
local function append(items, project, closed)
  for _, group in ipairs(project.groups) do
    local folded = closed or organize.folded(group.section)
    if not closed then
      local count = 0
      for _, session in ipairs(group.sessions) do
        if session.section == group.section then count = count + 1 end
      end
      items[#items + 1] = {
        id = ("section:%s:%s"):format(project.key, group.section.name), kind = "section",
        key = project.key, section = group.section, count = count,
      }
    end
    for _, session in ipairs(group.sessions) do
      if session.active or not folded then items[#items + 1] = session end
    end
  end
end

---@param ctx Naive.Context
---@return Naive.Node
return function(ctx)
  local outline = organize.sidebar_outline(ctx)
  local root = outline.root
  local items, open, others = {}, 0, {}
  if outline.rooted then
    if root then append(items, root, false) end
    for _, project in ipairs(outline.projects) do
      if project ~= root then others[#others + 1] = project end
    end
    if #others > 0 or not root then items[#items + 1] = { id = "up", kind = "up", up = others } end
    for _, project in ipairs(others) do append(items, project, true) end
    open = root and #root.sessions or 0
  else
    for _, host in ipairs(organize.computers(outline) or { { projects = outline.projects } }) do
      local hidden = false
      if host.label then
        items[#items + 1] = { id = "host:" .. (host.computer or ""), kind = "host", host = host }
        hidden = organize.folded(host)
      end
      for _, project in ipairs(host.projects) do
        open = open + #project.sessions
        if not hidden then
          items[#items + 1] = { id = "project:" .. project.key, kind = "project", group = project }
        end
        append(items, project, hidden or organize.folded(project))
      end
    end
  end
  return ui.list {
    key = "sessions",
    title = "Sessions",
    heading = ("  %s  %d"):format(root and projects.on(root.label, root.host) or "Sessions", open),
    button = " + ",
    on_button = pickers.new_session,
    items = items,
    active = ctx.active,
    follow_active = true,
    render = renderer(outline.rooted, ctx.sessions),
    keys = {
      ["."] = function(item)
        if not item or outline.rooted or item.kind == "host" then return end
        organize.root(item.kind == "project" and item.group.key or item.key or (organize.located(item)))
        if item.kind ~= "project" then return item.id end
      end,
      ["-"] = function()
        if not outline.rooted then return end
        organize.root()
        return root and "project:" .. root.key or nil
      end,
    },
    copy = function(selected)
      local titles = {}
      for _, item in ipairs(selected) do
        if item.kind == "host" then
          titles[#titles + 1] = item.host.label
        elseif item.kind == "project" then
          titles[#titles + 1] = item.group.label
        elseif not item.kind then
          titles[#titles + 1] = conversation.title(item)
        end
      end
      return table.concat(titles, "\n")
    end,
    on_activate = function(item)
      if item.kind == "up" then
        organize.root()
        return root and "project:" .. root.key or nil
      elseif item.kind then
        organize.fold(item.host or item.group or item.section)
      else
        naive.sessions.focus(item.id)
      end
    end,
  }
end
