local ui = require("naive.ui")
local conversation = require("naive.conversation")
local github = require("naive.github")
local git = require("naive.components.status_git")
local pickers = require("naive.pickers")
local windows = require("naive.windows")

local labels = {
  preparing = "Preparing", loading = "Loading", sending = "Sending", working = "Working",
  needs_input = "Awaiting input", done = "Done", interrupted = "Interrupted", error = "Failed",
}

local function link(text, style, click)
  local span = ui.span(text:gsub("%c", " "), style)
  span.on_click = click
  return span
end

---@param ctx Naive.Context
---@return Naive.Node
return function(ctx)
  local native = ui.surface(ctx.surfaces.statusline, { height = 1 })
  local s = ctx.session
  if not s or ctx.width < 54 then return native end

  -- Leave room for the mode, path, notices, pending requests and scroll position.
  local running, pending = 0, 0
  for _, other in ipairs(ctx.sessions) do
    if not other.active then
      if other.status == "needs_input" then pending = pending + 1
      elseif other.busy then running = running + 1 end
    end
  end
  local budget = ctx.width - 29 - (pending > 0 and 19 or 0) - (#ctx.terminals > 0 and 16 or 0)
  local icons = naive.g.statusline_icons ~= false
  local padding = ctx.width >= 100 and "  " or " "
  local sections = {}
  local gap = ""
  local function add(name, spans)
    local section = sections[name]
    local size = section and 3 or 2 * #padding
    if icons and not section then
      if name == "git" then size = size + 2 end
      if name == "agent" then size = size + 1 end
    end
    for _, span in ipairs(spans) do size = size + naive.str.width(span.text) end
    if size > budget then return false end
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

  local label = labels[s.status]
  if label and not (naive.tabs.key(s.id) and s.busy) then
    local icon = conversation.icons[s.status]
    local action = s.status == "needs_input" and pickers.requests or pickers.sessions
    add("activity", { link(icon.text .. " " .. label, icon.style, action) })
  end
  if running > 0 then
    add("activity", { link("↗ " .. running .. " running", "info", pickers.sessions) })
  end

  local agent = { link(conversation.agent(s.provider), "status_ink", pickers.agent) }
  agent[1].bold = true
  for _, option in ipairs(s.options) do
    if option.id == "model" or option.id == "reasoning" then
      agent[#agent + 1] = ui.span("  ")
      agent[#agent + 1] = link(option.label or option.value, "status_ink", function() pickers.options(option.id) end)
    end
  end
  local shows_agent = s.provider ~= "" and add("agent", agent)
  if shows_agent and not sections.activity then
    gap = padding
    budget = budget - #gap
  end
  local branch_width = budget - 2 * #padding - (icons and 4 or 2)
  if s.ready and branch_width >= 3 and naive.g.statusline_git ~= false then
    local repo = git(s.cwd)
    if repo.branch then
      local branch = naive.str.truncate(repo.branch, math.min(24, branch_width), "start")
      local spans = { link((icons and " " or "⎇ ") .. branch, "status_agent", windows.diff_right) }
      if repo.added and repo.added + repo.removed > 0 then
        spans[2] = link(" +" .. repo.added, "accent", windows.diff_right)
        spans[3] = link(" -" .. repo.removed, "removed", windows.diff_right)
      end
      if not add("git", spans) then add("git", { spans[1] }) end
    end
  end
  local pr = github.label(s)
  if pr ~= "" then add("git", { ui.span(pr, "special") }) end
  if not next(sections) then return native end

  -- The two edges face the center and sit on the panel background.
  local middle = sections.activity or {}
  if icons and sections.git then
    table.insert(sections.git, 1, ui.span("", "status_panel"))
    table.insert(middle, 1, ui.span("", "status_git"))
  end
  if sections.activity then middle[#middle + 1] = ui.span(padding)
  elseif sections.git and gap ~= "" then middle[#middle + 1] = ui.span(gap) end
  if icons and sections.agent then middle[#middle + 1] = ui.span("", "status_agent") end

  local row = { height = 1, shows_agent = shows_agent, native }
  local function append(name, line, background)
    if not line or #line == 0 then return end
    line.background = background
    if line ~= middle then line[#line + 1] = ui.span(padding) end
    local width = 0
    for _, span in ipairs(line) do width = width + naive.str.width(span.text) end
    row[#row + 1] = ui.text({ line }, { key = "status-" .. name, width = width })
  end
  append("git", sections.git, "status_git")
  append("activity", middle, "panel")
  append("agent", sections.agent, "status_agent")
  return ui.row(row)
end
