-- Live dependencies of a completed turn. Nothing here goes into its history.
local idle = require("naive.idle")
local ui = require("naive.ui")

local function target(session)
  local id = session.id
  local needs = session.status == "needs_input" or session.send_failed
  local title = (session.title or session.preview or "Session " .. id):gsub("[%c%s]+", " ")
  return {
    text = (needs and "Needs your input · " or "") .. title,
    click = function() naive.sessions.focus(id) end, warning = needs,
  }
end

local function scheduled(entry, sessions)
  local wait = entry.wait
  if entry.next then return { text = "Resuming…", standalone = true } end
  local item = { text = wait.name or wait.key }
  if wait.on == "session" then
    for _, other in ipairs(sessions) do
      if other.uuid == wait.key then item = target(other) break end
    end
  elseif wait.on == "pull_request" or wait.on == "activity" then
    local number = wait.key:match("/pull/(%d+)$")
    if number then
      item.text = wait.on == "activity" and "Watching PR #" .. number .. " for CI and review updates"
        or "PR #" .. number .. " to merge or close"
      item.standalone = wait.on == "activity"
      item.click = function() require("naive.links").open(wait.key) end
    end
  end
  if wait.problem then
    item.text = wait.problem .. " · " .. item.text
    item.warning = true
  end
  return item
end

-- Count direct reports for ordinary delegations. The epic view also includes
-- nested tasks and keeps open pull requests in review until they merge.
local function summary(session, sessions, pending, width)
  local done, total = 0, pending
  if session.links and session.links["epic:notes"] then
    local epic = require("naive.epic")
    local tasks = epic.tasks(sessions, session.id)
    done, total = epic.done(tasks), #tasks
  else
    for _, child in ipairs(sessions) do
      if child.parent == session.id and child.links and child.links["naive:report"] == "sent" then
        total = total + 1
        if child.status == "done" or child.status == "saved" then done = done + 1 end
      end
    end
  end
  local label = "Waiting for " .. pending .. " agents"
  local progress = (" · %d of %d completed"):format(done, total)
  if naive.str.width(label .. progress) + 6 > width then progress = (" · %d/%d"):format(done, total) end
  if naive.str.width(label .. progress) + 6 > width then progress = "" end
  if naive.str.width(label) + 6 > width then label = pending .. " agents" end
  return { text = label .. progress .. " ▸", standalone = true, click = require("naive.subagents").pick }
end

local function reasons(session, sessions, width)
  -- Show requests and lookup failures even if only one row fits.
  local items, warnings = {}, 0
  local function add(item)
    if item.warning then warnings = warnings + 1 end
    table.insert(items, item.warning and warnings or #items + 1, item)
  end
  local children = idle.pending(sessions)[session.id] or {}
  if #children >= 3 then
    for _, child in ipairs(children) do
      if child.status == "needs_input" or child.send_failed then
        add(target(child))
        break
      end
    end
    add(summary(session, sessions, #children, width))
  else
    for _, child in ipairs(children) do add(target(child)) end
  end
  local count = session.background or 0
  if count > 0 then
    add({ text = count .. " background task" .. (count == 1 and "" or "s") })
  end
  for _, entry in ipairs(idle.schedules(session)) do
    if entry.wait and (entry.action == "prompt" or entry.action == "activity") then
      add(scheduled(entry, sessions))
    end
  end
  return items, #children
end

---@param ctx Naive.TranscriptFooterContext
return function(ctx, notice)
  local session
  for _, s in ipairs(ctx.sessions) do
    if s.id == ctx.session then session = s break end
  end
  if not session or session.busy or session.send_failed then return end
  local items, agents = reasons(session, ctx.sessions, ctx.width)
  if #items == 0 then return end

  -- Keep history visible even when many tasks are running.
  local rows = {}
  if ctx.height >= 3 then rows[1] = notice or "" end
  local limit = math.min(4, math.max(1, ctx.height - #rows - 1))
  local grouped = agents == 2 and agents == #items and limit >= 3 and ctx.width >= 26
  if grouped then
    rows[#rows + 1] = { ui.span("  ◷ ", "special"), ui.span("Waiting for " .. agents .. " agents", "muted") }
    limit = limit - 1
  end
  for i = 1, math.min(limit, #items) do
    local item = items[i]
    local suffix = i == limit and i < #items and " +" .. (#items - i) or ""
    local prefix = (grouped or item.standalone or item.warning) and "" or "Waiting for "
    local marker = item.warning and "  ! " or grouped and "    ↳ " or "  ◷ "
    local room = math.max(0, ctx.width - #suffix - naive.str.width(marker))
    local text = item.text:gsub("%c", " ")
    if prefix ~= "" and naive.str.width(prefix .. text) > room then
      prefix = room >= 24 and "Awaiting " or ""
    end
    local label = naive.str.truncate(prefix .. text, room)
    local span = ui.span(label, item.warning and "warning" or item.click and "info" or "muted")
    span.on_click = item.click
    local line = { ui.span(marker, item.warning and "warning" or "special"), span }
    if suffix ~= "" then line[#line + 1] = ui.span(suffix, "muted") end
    rows[#rows + 1] = line
  end
  if not grouped and #items == 1 and limit >= 2 and not items[1].warning and not items[1].standalone
    and (session.background or 0) == 0 and ctx.width >= 29 then
    rows[#rows + 1] = { ui.span("    Will resume automatically", "muted") }
  end
  return rows
end
