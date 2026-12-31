local ui = require("naive.ui")
local idle = require("naive.idle")
local conversation = require("naive.conversation")
local github = require("naive.github")
local pickers = require("naive.pickers")
local windows = require("naive.defaults.window_actions")
local M = {}

local function link(text, style, click)
  local span = ui.span(text:gsub("%c", " "), style)
  span.on_click = click
  return span
end

local modes = {
  normal = { "NORMAL", "normal" },
  insert = { "INSERT", "insert" },
  terminal = { "TERMINAL", "terminal" },
  visual = { "VISUAL", "visual" },
  visual_line = { "V-LINE", "visual" },
  visual_block = { "V-BLOCK", "visual" },
  replace = { "REPLACE", "insert" },
}

function M.mode()
  local mode = modes[naive.mode()] or modes.normal
  local function badge(label)
    return { ui.span(" " .. label .. " ", "statusline." .. mode[2], true) }
  end
  return { badge(mode[1]), badge(mode[1]:sub(1, 1)) }
end

function M.host(ctx)
  local target = ctx.terminal or ctx.session
  if target and target.host then
    return { ui.span("@" .. naive.str.truncate(target.host:gsub("%c", " "), 20), "statusline.git", true) }
  end
end

function M.git(ctx)
  local repo = ctx.repo
  if not repo or not repo.branch then
    return
  end
  local icon = naive.g.statusline_icons ~= false and " " or "⎇ "
  local branch = link(icon .. naive.str.truncate(repo.branch, 24, "start"), "statusline.git", windows.diff_right)
  local full = { branch }
  if repo.added and repo.added + repo.removed > 0 then
    full[2] = link(" +" .. repo.added, "success", windows.diff_right)
    full[3] = link(" -" .. repo.removed, "removed", windows.diff_right)
  end
  local ahead = (repo.ahead or 0) > 0 and link(" ↑" .. repo.ahead, "info", windows.diff_right) or nil
  full[#full + 1] = ahead
  return { full, { branch, ahead }, { branch } }
end

local pr_order = { conflicts = 1, open = 2, linked = 3, merged = 4, closed = 5 }

local function pr_state(entry)
  return entry.conflicting and "conflicts" or entry.state
end

local function pr_number(entry, label)
  local state = pr_state(entry)
  return link(label, pr_order[state] and "statusline.pr." .. state or "special", function()
    require("naive.links").open(entry.url)
  end)
end

local function pr_count(label, state, get_items)
  return link(label, "statusline.pr." .. state, function()
    local items = get_items()
    local links = require("naive.links")
    if #items == 1 then return links.open(items[1].url) end
    local pattern = require("naive.github.api").pull_url
    ui.select(items, {
      preset = "dropdown", prompt = "Pull requests", action = "open",
      format_item = function(entry)
        return entry.label .. "  " .. entry.url:match(pattern)
      end,
    }, function(entry)
      if entry then links.open(entry.url) end
    end)
  end)
end

function M.prs(ctx)
  if not ctx.session then return end
  local entries = github.pull_requests(ctx.session)
  if #entries == 0 then return end
  if #entries == 1 then return { pr_number(entries[1], entries[1].label) } end
  local groups, order = {}, {}
  for _, entry in ipairs(entries) do
    local state = pr_state(entry)
    if not groups[state] then
      groups[state] = {}
      order[#order + 1] = state
    end
    table.insert(groups[state], entry)
  end
  table.sort(order, function(a, b) return (pr_order[a] or 6) < (pr_order[b] or 6) end)

  local first = groups[order[1]]
  local function overflow(shown)
    return pr_count(" +" .. (#entries - shown), "more", function()
      local items = table.move(first, shown + 1, #first, 1, {})
      for i = 2, #order do
        local group = groups[order[i]]
        table.move(group, 1, #group, #items + 1, items)
      end
      return items
    end)
  end

  local variants = {}
  local function add_groups(compact, limit)
    local spans = {}
    for index = 1, limit do
      local state = order[index]
      local group = groups[state]
      if index > 1 then spans[#spans + 1] = ui.span(" · ", "muted") end
      if compact and #group > 1 and (state == "merged" or state == "closed") then
        spans[#spans + 1] = pr_count(#group .. " " .. state, state, function() return group end)
      else
        if ctx.width and #group * 2 > ctx.width then return end
        for i, entry in ipairs(group) do
          if i > 1 then spans[#spans + 1] = ui.span(", ", "muted") end
          local label = i == #group and entry.label or "#" .. entry.number
          spans[#spans + 1] = pr_number(entry, label)
        end
      end
    end
    if limit < #order then
      spans[#spans + 1] = overflow(#first)
    end
    variants[#variants + 1] = spans
  end
  add_groups(false, #order)
  if (groups.merged and #groups.merged > 1) or (groups.closed and #groups.closed > 1) then add_groups(true, #order) end
  if #order > 1 and #first > 1 then add_groups(false, 1) end
  local lead = pr_number(first[1], first[1].label)
  local more = overflow(1)
  variants[#variants + 1] = { lead, more }
  variants[#variants + 1] = { pr_number(first[1], "#" .. first[1].number), more }
  return variants
end

function M.notice(ctx)
  if ctx.notice then
    return { link(ctx.notice, "text") }
  end
end

local home = os.getenv("HOME")
function M.path(ctx)
  if ctx.notice or ctx.header then
    return
  end
  local target = ctx.terminal or ctx.session
  local path = target and target.cwd or "Home"
  if home and target and not target.host and (path == home or path:sub(1, #home + 1) == home .. "/") then
    path = "~" .. path:sub(#home + 1)
  end
  return { link(path, "text", pickers.projects) }
end

local standard = { Prompt = true, Transcript = true, Sessions = true, Requests = true, Terminal = true, [""] = true }
function M.panel(ctx)
  local title = ctx.panel and ctx.panel.title
  if not ctx.notice and not ctx.terminal and title and not standard[title] then
    return { link(title, "muted") }
  end
end

function M.position(ctx)
  local position = not ctx.notice and windows.position(ctx.conversation_window)
  if position then
    return { ui.span(position, "normal") }
  end
end

function M.pending(ctx)
  local count = 0
  for _, other in ipairs(ctx.sessions) do
    if not other.active and conversation.status(other) == "needs_input" then
      count = count + 1
    end
  end
  if count > 0 then
    return {
      { link(count .. " awaiting input", "warning", pickers.requests) },
      { link(count .. " pending", "warning", pickers.requests) },
    }
  end
end

local labels = {
  preparing = "Preparing",
  loading = "Loading",
  sending = "Sending",
  working = "Working",
  waiting = "Waiting",
  needs_input = "Awaiting input",
  done = "Done",
  interrupted = "Interrupted",
  error = "Failed",
}

function M.activity(ctx)
  local s = ctx.session
  if not s or ctx.notice then
    return
  end
  local status = conversation.status(s)
  if ctx.scope == "workspace" or ctx.terminal then
    if status == "needs_input" then
      return { link("Agent awaiting input", "warning", pickers.requests) }
    end
    if s.busy then
      return { link("Agent working", "info", pickers.sessions) }
    end
    return
  end
  if not s.busy and idle.waiting(s, idle.pending(ctx.sessions)) then
    status = "waiting"
  end
  if labels[status] and not (naive.tabs.key() and s.busy) then
    local icon = conversation.icons[status]
    local action = status == "needs_input" and pickers.requests or pickers.sessions
    return { link(icon.text .. " " .. labels[status], icon.style, action) }
  end
end

function M.running(ctx)
  if ctx.notice then
    return
  end
  local count = 0
  for _, other in ipairs(ctx.sessions) do
    if not other.active and other.busy and conversation.status(other) ~= "needs_input" and not idle.subagent(other) then
      count = count + 1
    end
  end
  if count > 0 then
    return { link("↗ " .. count .. " running", "info", pickers.sessions) }
  end
end

function M.terminals(ctx)
  if not ctx.notice and #ctx.terminals > 0 then
    return {
      { link("Terminals · " .. #ctx.terminals, "info", pickers.terminals) },
      { link(">_ " .. #ctx.terminals, "info", pickers.terminals) },
    }
  end
end

function M.context(ctx)
  local context = ctx.session and ctx.session.context
  if not ctx.notice and not ctx.terminal and ctx.scope ~= "workspace" and context and context.used > 0 then
    local percent = math.min(100, math.floor(100 * context.used / context.limit + 0.5))
    return { ui.span("ctx " .. percent .. "%", percent >= 80 and "warning" or "muted") }
  end
end

return M
