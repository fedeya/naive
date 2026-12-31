local ui = require("naive.ui")
local pickers = require("naive.pickers")
local conversation = require("naive.conversation")
local github = require("naive.github")
local schedules = require("naive.schedules")
local organize = require("naive.sessions")
local projects = require("naive.projects")
local rows = require("naive.session_rows")
local terminals = require("naive.terminals")

---@param list Naive.SidebarFilter[]
---@return table<string, boolean>
local function duplicate_labels(list)
  local seen, dupes = {}, {}
  for _, project in ipairs(list) do
    if seen[project.label] then
      dupes[project.label] = true
    else
      seen[project.label] = true
    end
  end
  return dupes
end

---@param session Naive.Session
---@param count? integer
---@param show_project boolean
---@param dupes table<string, boolean>
---@return Naive.Span[]
local function details(session, count, show_project, dupes)
  local spans = {}
  local function push(text, style, priority)
    local span = ui.span((#spans > 0 and " " or "") .. text, style)
    if priority then span.priority = priority end
    spans[#spans + 1] = span
  end
  local prs = github.pull_requests(session)
  for _, entry in ipairs(prs) do
    if entry.state == "open" or entry.state == "linked" then
      local gap = #spans > 0 and " " or ""
      local span = ui.span(gap .. "#" .. entry.number .. (entry.conflicting and "!" or ""),
        entry.conflicting and "warning" or "sidebar.detail")
      if entry.conflicting then span.priority = 3 end
      spans[#spans + 1] = span
    end
  end
  local waits = schedules.label(session)
  if waits ~= "" then push(waits, "sidebar.detail") end
  if count and count > 0 then push(">_ " .. count, "sidebar.detail") end
  if show_project then
    local _, label = organize.group(session)
    local tag = rows.project_tag(session, dupes[label])
    if #spans > 0 then tag.text = " " .. tag.text end
    spans[#spans + 1] = tag
  end
  return spans
end

---@param section Naive.SidebarSection
---@return Naive.Span[]?
local function section_marks(section)
  if section.id ~= "working" then return nil end
  local working, waiting = 0, 0
  for _, session in ipairs(section.sessions) do
    if session.waiting then
      waiting = waiting + 1
    else
      working = working + 1
    end
  end
  local spans = {}
  if working > 0 then
    local icon = conversation.icons.working
    spans[#spans + 1] = ui.span(icon.text .. " " .. working, icon.style)
  end
  if waiting > 0 then
    local icon = conversation.icons.waiting
    spans[#spans + 1] = ui.span((#spans > 0 and "  " or "") .. icon.text .. " " .. waiting, icon.style)
  end
  return #spans > 0 and spans or nil
end

---@param ctx Naive.Context
---@return Naive.Node
return function(ctx)
  local plan = organize.arranged(ctx)
  local counts = terminals.counts(ctx)
  local filter = plan.filter
  local show_project = not filter and #plan.projects > 1
  local dupes = show_project and duplicate_labels(plan.projects) or {}

  local list = { filter = filter, projects = plan.projects }
  for _, section in ipairs(plan.sections) do
    local folded = section.target and organize.folded(section.target)
    if section.label then
      list[#list + 1] = rows.heading("section:" .. section.id, section.target,
        ui.span(section.label, section.style or "muted"), #section.sessions, { right = section_marks(section) })
    end
    for _, session in ipairs(section.sessions) do
      if session.active or not folded then
        local count = counts[session.id]
        local row = rows.session(session, {
          right = details(session, count, show_project, dupes),
          sessions = ctx.sessions,
        })
        row.min_text = count and count > 0 and #row.right == 1 and 4 or 12
        row.project = organize.located(session)
        list[#list + 1] = row
      end
    end
  end

  local document, reader = rows.mount(ctx, "sessions", list, { title = "Sessions" })
  local heading = filter
    and ("  ‹ %s  %d"):format(projects.on(filter.label, filter.host), plan.open)
    or ("  Sessions  %d"):format(plan.open)
  local button = ui.span(" + ", "info")
  button.on_click = function()
    if filter then
      pickers.new_session(nil, nil, filter.root, filter.host)
    else
      pickers.new_session()
    end
  end
  local divider
  if ctx.height >= 8 then
    divider = ui.text(function(width)
      local line = ui.span(" " .. string.rep("─", width - 2), "line")
      return { { line, background = "panel" } }
    end, { height = 1, dim_with = reader })
  end
  return ui.column {
    ui.row {
      ui.text(function()
        local state = ui.document_state(reader)
        local title = ui.span(heading, state and state.focused and "normal" or "text", true)
        if filter then
          title.on_click = function() organize.root() end
        elseif #plan.projects > 1 then
          title.on_click = rows.pick_project
        end
        return { { title, background = "panel" } }
      end, { dim_with = reader }),
      ui.text({ { button, background = "panel" } }, { width = 3, dim_with = reader }),
      height = 1,
    },
    divider,
    document,
  }
end
