local ui = require("naive.ui")
local idle = require("naive.idle")
local conversation = require("naive.conversation")
local github = require("naive.github")
local git = require("naive.components.status_git")
local pickers = require("naive.pickers")
local windows = require("naive.windows")

local labels = {
  preparing = "Preparing", loading = "Loading", sending = "Sending", working = "Working",
  waiting = "Waiting", needs_input = "Awaiting input", done = "Done", interrupted = "Interrupted", error = "Failed",
}

local function link(text, style, click)
  local span = ui.span(text:gsub("%c", " "), style)
  span.on_click = click
  return span
end

---The mounted computer that what you type reaches, or nothing for this one.
---@param session Naive.Session
---@param width integer Of the whole line.
---@return string?
local function computer(session, width)
  local target = naive.terminals.current() or session
  local room = math.min(20, width - 17)
  return target.host and room > 0 and "@" .. naive.str.truncate(target.host, room) or nil
end

---@param ctx Naive.Context
---@param scope? "workspace"
---@return Naive.Node?
return function(ctx, scope)
  local native = ui.surface(ctx.surfaces.statusline, { height = 1 })
  local s = ctx.session
  if not s then git(nil) return native end
  local position = windows.position(ctx.conversation_window)
  local host = computer(s, ctx.width)
  if ctx.width < 54 then
    git(nil)
    local row, room = { native, height = 1 }, ctx.width - 14
    for _, text in ipairs({ host or "", position or "" }) do
      local width = naive.str.width(text) + 2
      if width > 2 and width <= room then
        room = room - width
        local style = text == host and "special" or "normal"
        row[#row + 1] = ui.text({ { ui.span(" " .. text .. " ", style), background = "panel" } }, { width = width })
      end
    end
    return #row > 1 and ui.row(row) or native
  end

  local running, pending = 0, 0
  for _, other in ipairs(ctx.sessions) do
    if not other.active then
      if conversation.status(other) == "needs_input" then pending = pending + 1
      elseif other.busy and not idle.subagent(other) then running = running + 1 end
    end
  end
  local budget = ctx.width - 31 - (pending > 0 and 19 or 0) - (#ctx.terminals > 0 and 16 or 0)
  local icons = naive.g.statusline_icons ~= false
  local padding = ctx.width >= 100 and "  " or " "
  local sections = {}
  local function add(name, spans, always)
    local section = sections[name]
    local size = section and 3 or 2 * #padding
    if icons and name == "git" and not section then size = size + 1 end
    for _, span in ipairs(spans) do size = size + naive.str.width(span.text) end
    if size > budget and not always then return false end
    budget = budget - size
    if section then
      section[#section + 1] = ui.span(" · ", "muted")
    else
      section = { ui.span(padding) }
      sections[name] = section
    end
    for _, span in ipairs(spans) do section[#section + 1] = span end
    return true
  end

  if host then add("git", { ui.span(host, "statusline.git", true) }, true) end
  if position then add("activity", { ui.span(position, "normal") }) end
  local status = conversation.status(s)
  if not s.busy and idle.waiting(s, idle.pending(ctx.sessions)) then status = "waiting" end
  local label = labels[status]
  if scope ~= "workspace" and label and not (naive.tabs.key() and s.busy) then
    local icon = conversation.icons[status]
    local action = status == "needs_input" and pickers.requests or pickers.sessions
    add("activity", { link(icon.text .. " " .. label, icon.style, action) })
  end
  if running > 0 then
    add("activity", { link("↗ " .. running .. " running", "info", pickers.sessions) })
  end

  local branch_width = budget - 2 * #padding - (icons and 3 or 2)
  if s.ready and branch_width >= 3 and naive.g.statusline_git ~= false then
    local repo = git(s.cwd, s.host)
    if repo.branch then
      local branch = naive.str.truncate(repo.branch, math.min(24, branch_width), "start")
      local spans = { link((icons and " " or "⎇ ") .. branch, "statusline.git", windows.diff_right) }
      local ahead = (repo.ahead or 0) > 0 and ui.span(" ↑" .. repo.ahead, "info") or nil
      local short = { spans[1], ahead }
      if repo.added and repo.added + repo.removed > 0 then
        spans[2] = link(" +" .. repo.added, "success", windows.diff_right)
        spans[3] = link(" -" .. repo.removed, "removed", windows.diff_right)
      end
      spans[#spans + 1] = ahead
      if not add("git", spans) and not add("git", short) then add("git", { spans[1] }) end
    end
  else
    git(nil)
  end
  if scope ~= "workspace" and s.context and s.context.used > 0 then
    local percent = math.min(100, math.floor(100 * s.context.used / s.context.limit + 0.5))
    add("activity", { ui.span("ctx " .. percent .. "%", percent >= 80 and "warning" or "muted") })
  end
  for _, entry in ipairs(github.pull_requests(s)) do
    local style = entry.conflicting and "warning" or "special"
    add("git", { link(entry.label, style, function() require("naive.links").open(entry.url) end) })
  end
  if not next(sections) then return native end

  local row = { height = 1 }
  local function append(name, line, background)
    line.background = background
    local width = 0
    for _, span in ipairs(line) do width = width + naive.str.width(span.text) end
    row[#row + 1] = ui.text({ line }, { key = "status-" .. name, width = width })
  end
  if sections.git then
    row[1] = ui.surface(ctx.surfaces.mode, { width = 10 })
    table.insert(sections.git, ui.span(padding))
    append("git", sections.git, "statusline.git")
    if icons then append("edge", { ui.span("", "statusline.git.edge") }, "panel") end
  end
  row[#row + 1] = native
  if sections.activity then
    table.insert(sections.activity, ui.span(padding))
    append("activity", sections.activity, "panel")
  end
  return ui.row(row)
end
