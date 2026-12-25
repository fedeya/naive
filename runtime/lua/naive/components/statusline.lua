local ui = require("naive.ui")
local conversation = require("naive.conversation")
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

---One piece of the status line. The array holds its spans from the longest
---version to the shortest, and the first one that fits is shown.
---@class Naive.StatusSegment
---@field side "left"|"right" Next to the mode, or at the right edge.
---@field [integer] Naive.Span[]

---@class Naive.StatusView
---@field scope? "workspace" Set while a terminal tab or zoomed terminal owns the row.
---@field room fun(side: "left"|"right"): integer Cells left for the spans of the next segment on that side.

-- Each entry gets the render context and a Naive.StatusView. It returns a
-- segment or an array of them. Entries run in order and the room runs out, so
-- lower orders win.
local slot = ui.slot("statusline")

slot:add("position", function(ctx)
  local position = windows.position(ctx.conversation_window)
  if position then return { side = "right", { ui.span(position, "normal") } } end
end, { order = 10 })

slot:add("status", function(ctx, view)
  local s = ctx.session
  local label = labels[s.status]
  if view.scope == "workspace" or not label or (naive.tabs.key() and s.busy) then return end
  local icon = conversation.icons[s.status]
  local action = s.status == "needs_input" and pickers.requests or pickers.sessions
  return { side = "right", { link(icon.text .. " " .. label, icon.style, action) } }
end, { order = 20 })

slot:add("running", function(ctx)
  local running = 0
  for _, other in ipairs(ctx.sessions) do
    if not other.active and other.status ~= "needs_input" and other.busy then running = running + 1 end
  end
  if running > 0 then return { side = "right", { link("↗ " .. running .. " running", "info", pickers.sessions) } } end
end, { order = 30 })

slot:add("git", function(ctx, view)
  local s = ctx.session
  local icons = naive.g.statusline_icons ~= false
  -- The icon and its space take two cells.
  local branch_width = view.room("left") - 2
  if not s.ready or branch_width < 3 or naive.g.statusline_git == false then return end
  local repo = git(s.cwd)
  if not repo.branch then return end
  local branch = naive.str.truncate(repo.branch, math.min(24, branch_width), "start")
  local spans = { link((icons and " " or "⎇ ") .. branch, "statusline.git", windows.diff_right) }
  local ahead = (repo.ahead or 0) > 0 and ui.span(" ↑" .. repo.ahead, "info") or nil
  local short = { spans[1], ahead }
  if repo.added and repo.added + repo.removed > 0 then
    spans[2] = link(" +" .. repo.added, "success", windows.diff_right)
    spans[3] = link(" -" .. repo.removed, "removed", windows.diff_right)
  end
  spans[#spans + 1] = ahead
  return { side = "left", spans, short, { spans[1] } }
end, { order = 40 })

slot:add("context", function(ctx, view)
  local s = ctx.session
  if view.scope == "workspace" or not s.context or s.context.used <= 0 then return end
  local percent = math.min(100, math.floor(100 * s.context.used / s.context.limit + 0.5))
  return { side = "right", { ui.span("ctx " .. percent .. "%", percent >= 80 and "warning" or "muted") } }
end, { order = 50 })

---@param ctx Naive.Context
---@param scope? "workspace"
---@return Naive.Node?
return function(ctx, scope)
  local native = ui.surface(ctx.surfaces.statusline, { height = 1 })
  local s = ctx.session
  if not s then return native end
  if ctx.width < 54 then
    local position = windows.position(ctx.conversation_window)
    if not position or naive.str.width(position) + 16 > ctx.width then return native end
    local line = { ui.span(" " .. position .. " ", "normal"), background = "panel" }
    return ui.row { native, ui.text({ line }, { width = naive.str.width(position) + 2 }), height = 1 }
  end

  -- Leave room for the mode, path, notices, pending requests and scroll position.
  local pending = 0
  for _, other in ipairs(ctx.sessions) do
    if not other.active and other.status == "needs_input" then pending = pending + 1 end
  end
  local budget = ctx.width - 31 - (pending > 0 and 19 or 0) - (#ctx.terminals > 0 and 16 or 0)
  local icons = naive.g.statusline_icons ~= false
  local padding = ctx.width >= 100 and "  " or " "
  ---@type table<"left"|"right", Naive.Span[]>
  local sections = {}
  -- What a segment costs besides its spans: the padding of a new section, or a separator.
  local function overhead(side)
    if sections[side] then return 3 end
    return 2 * #padding + (icons and side == "left" and 1 or 0)
  end
  local function add(side, spans)
    local size = overhead(side)
    for _, span in ipairs(spans) do size = size + naive.str.width(span.text) end
    if size > budget then return false end
    budget = budget - size
    local section = sections[side]
    if section then
      section[#section + 1] = ui.span(" · ", "muted")
    else
      section = { ui.span(padding) }
      sections[side] = section
    end
    for _, span in ipairs(spans) do section[#section + 1] = span end
    return true
  end

  ---@type Naive.StatusView
  local view = { scope = scope, room = function(side) return budget - overhead(side) end }
  for _, segments in slot:each(ctx, view) do
    if segments.side then segments = { segments } end
    for _, segment in ipairs(segments) do
      assert(segment.side == "left" or segment.side == "right", "a status segment needs a side")
      for _, spans in ipairs(segment) do
        if add(segment.side, spans) then break end
      end
    end
  end
  if not next(sections) then return native end

  -- Location starts on the left, next to the mode. Activity stays on the right.
  local row = { height = 1 }
  local function append(name, line, background)
    line.background = background
    local width = 0
    for _, span in ipairs(line) do width = width + naive.str.width(span.text) end
    row[#row + 1] = ui.text({ line }, { key = "status-" .. name, width = width })
  end
  if sections.left then
    -- Fit the longest mode label so the sections stay in place.
    row[1] = ui.surface(ctx.surfaces.mode, { width = 10 })
    table.insert(sections.left, ui.span(padding))
    append("git", sections.left, "statusline.git")
    if icons then append("edge", { ui.span("", "statusline.git.edge") }, "panel") end
  end
  row[#row + 1] = native
  if sections.right then
    table.insert(sections.right, ui.span(padding))
    append("activity", sections.right, "panel")
  end
  return ui.row(row)
end
