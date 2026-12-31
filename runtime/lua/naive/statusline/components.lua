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

function M.prs(ctx)
  if not ctx.session then
    return
  end
  local spans = {}
  for _, entry in ipairs(github.pull_requests(ctx.session)) do
    if #spans > 0 then
      spans[#spans + 1] = ui.span(" · ", "muted")
    end
    local style = entry.conflicting and "warning" or "special"
    spans[#spans + 1] = link(entry.label, style, function()
      require("naive.links").open(entry.url)
    end)
  end
  return spans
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
