local ui = require("naive.ui")
local conversation = require("naive.conversation")
local git = require("naive.components.status_git")
local pickers = require("naive.pickers")
local windows = require("naive.windows")

local labels = {
  preparing = "Preparing", loading = "Loading", sending = "Sending", working = "Working",
  needs_input = "Awaiting input", done = "Done", interrupted = "Interrupted", error = "Failed",
}
-- The label of each mode and the mode whose color it takes.
local modes = {
  normal = { "NORMAL", "normal" }, insert = { "INSERT", "insert" }, replace = { "REPLACE", "insert" },
  visual = { "VISUAL", "visual" }, visual_line = { "V-LINE", "visual" }, visual_block = { "V-BLOCK", "visual" },
  terminal = { "TERMINAL", "terminal" },
}
-- Panels that the layout already names.
local known = { [""] = true, Prompt = true, Transcript = true, Sessions = true, Requests = true, Terminal = true }

local function link(text, style, click)
  local span = ui.span(text:gsub("%c", " "), style)
  span.on_click = click
  return span
end

---One piece of the status line. The array holds its spans from the longest
---version to the shortest, and the first one that fits is shown.
---@class Naive.StatusSegment
---@field side "left"|"center"|"right" Next to the mode, in the space between, or at the right edge.
---@field background? string Highlight of a block of its own. The spans are drawn as given, without padding or a separator.
---@field [integer] Naive.Span[]

---@class Naive.StatusView
---@field scope? "workspace" Set while a terminal tab or zoomed terminal owns the row.
---@field header? boolean A header above the workspace shows the project.
---@field room fun(side: "left"|"center"|"right"): integer Cells left for the spans of the next segment on that side.

-- Each entry gets the render context and a Naive.StatusView. It returns a
-- segment or an array of them. Entries run in order and the room runs out, so
-- lower orders win. The center takes what the sides leave.
local slot = ui.slot("statusline")

slot:add("mode", function(ctx)
  local label, style = table.unpack(modes[ctx.mode] or modes.normal)
  style = "statusline.mode." .. style
  -- Fit the longest label so the rest of the row stays in place.
  local gap = 10 - #label
  local text = (" "):rep(gap // 2) .. label .. (" "):rep(gap - gap // 2)
  return { side = "left", background = style, { ui.span(text, style) } }
end, { order = 0 })

slot:add("pending", function(ctx)
  local pending = 0
  for _, other in ipairs(ctx.sessions) do
    if not other.active and other.status == "needs_input" then pending = pending + 1 end
  end
  if pending == 0 then return end
  return {
    side = "right",
    { ui.span(pending .. " awaiting input", "warning") }, { ui.span(pending .. " pending", "warning") },
  }
end, { order = 2 })

slot:add("agent", function(ctx, view)
  local s = ctx.session
  if view.scope ~= "workspace" or ctx.notice or not s then return end
  if s.status == "needs_input" then return { side = "right", { ui.span("Agent awaiting input", "warning") } } end
  if s.busy then return { side = "right", { ui.span("Agent working", "info") } } end
end, { order = 6 })

slot:add("terminals", function(ctx)
  if ctx.notice or #ctx.terminals == 0 then return end
  return { side = "right", { ui.span("Terminals · " .. #ctx.terminals, "info") } }
end, { order = 8 })

slot:add("position", function(ctx)
  local position = windows.position(ctx.conversation_window)
  if position then return { side = "right", { ui.span(position, "normal") } } end
end, { order = 10 })

slot:add("status", function(ctx, view)
  local s = ctx.session
  local label = s and labels[s.status]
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
  if not s or not s.ready or branch_width < 3 or naive.g.statusline_git == false then return end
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
  if view.scope == "workspace" or not s or not s.context or s.context.used <= 0 then return end
  local percent = math.min(100, math.floor(100 * s.context.used / s.context.limit + 0.5))
  return { side = "right", { ui.span("ctx " .. percent .. "%", percent >= 80 and "warning" or "muted") } }
end, { order = 50 })

-- The least urgent piece of the sides, so it is the first to go.
slot:add("panel", function(ctx)
  local title = ctx.focus and ctx.focus.title
  if ctx.notice or not ctx.session or not title or known[title] then return end
  return { side = "right", { link(title, "muted") } }
end, { order = 70 })

-- The center runs last, with the room that the sides left.
slot:add("notice", function(ctx, view)
  local room = view.room("center")
  if not ctx.notice or room < 1 then return end
  return { side = "center", { link(naive.str.truncate(ctx.notice, room), "text") } }
end, { order = 90 })

slot:add("path", function(ctx, view)
  local room = view.room("center")
  if ctx.notice or view.header or room < 2 then return end
  local path = ctx.session and conversation.path(ctx.session.cwd) or "Home"
  -- Keep the end of the directory visible.
  return { side = "center", { link(naive.str.truncate(path, room, "start"), "text", pickers.projects) } }
end, { order = 95 })

local backgrounds = { left = "statusline.git", center = "panel", right = "panel" }

---@param ctx Naive.Context
---@param opts? {scope?: "workspace", header?: boolean}
---@return Naive.Node
return function(ctx, opts)
  opts = opts or {}
  local icons = naive.g.statusline_icons ~= false
  local padding = ctx.width >= 100 and "  " or " "
  local free = ctx.width
  -- Cells that the sides leave for the center: 21 in a wide row, down to 8 in
  -- a narrow one, and whatever a mode of ten leaves in a tiny one.
  local reserve = math.min(21, math.max(8, ctx.width - 33), math.max(0, ctx.width - 10))
  ---@type table<string, {name: string, background: string, own?: boolean, spans: Naive.Span[]}[]>
  local sides = { left = {}, center = {}, right = {} }

  -- The block that the next segment of a side joins, if one is open.
  local function open(side)
    local last = sides[side][#sides[side]]
    return last and not last.own and last or nil
  end
  -- What a segment costs besides its spans: a separator, or the padding and edge of a new block.
  local function overhead(side)
    if open(side) then return 3 end
    if side == "center" then return 2 end
    return 2 * #padding + (icons and side == "left" and 1 or 0)
  end
  local function limit(side)
    return free - (side == "center" and 0 or reserve)
  end
  local function add(name, segment, spans)
    local side, own = segment.side, segment.background ~= nil
    local size = own and 0 or overhead(side)
    for _, span in ipairs(spans) do size = size + naive.str.width(span.text) end
    if size > limit(side) then return false end
    -- Nothing to draw. A node needs at least one cell.
    if own and size == 0 then return true end
    free = free - size
    local block = not own and open(side)
    if block then
      block.spans[#block.spans + 1] = ui.span(" · ", "muted")
    else
      -- A block of its own takes the name of its entry, and a shared one the name of its side.
      block = { name = own and name or side, background = segment.background or backgrounds[side], own = own, spans = {} }
      if not own then block.spans[1] = ui.span(side == "center" and "  " or padding) end
      table.insert(sides[side], block)
    end
    for _, span in ipairs(spans) do block.spans[#block.spans + 1] = span end
    return true
  end

  ---@type Naive.StatusView
  local view = {
    scope = opts.scope, header = opts.header,
    room = function(side) return limit(side) - overhead(side) end,
  }
  for name, segments in slot:each(ctx, view) do
    if segments.side then segments = { segments } end
    for _, segment in ipairs(segments) do
      assert(sides[segment.side], "a status segment needs a side")
      for _, spans in ipairs(segment) do
        if add(name, segment, spans) then break end
      end
    end
  end

  local row, used = { height = 1 }, {}
  local function append(name, line, background, fill)
    line.background = background
    local width = 0
    for _, span in ipairs(line) do width = width + naive.str.width(span.text) end
    -- A side split by another block repeats its name.
    used[name] = (used[name] or 0) + 1
    local key = "status-" .. name .. (used[name] > 1 and "-" .. used[name] or "")
    row[#row + 1] = ui.text({ line }, { key = key, width = not fill and width or nil })
  end
  for _, side in ipairs({ "left", "center", "right" }) do
    for i, block in ipairs(sides[side]) do
      if not block.own and side ~= "center" then block.spans[#block.spans + 1] = ui.span(padding) end
      append(block.name, block.spans, block.background)
      if side == "left" and icons and not block.own and i == #sides.left then
        append("edge", { ui.span("", "statusline.git.edge") }, "panel")
      end
    end
    -- The rest of the row keeps the panel color and pushes the right side to the edge.
    if side == "center" and free > 0 then append("fill", {}, "panel", true) end
  end
  return ui.row(row)
end
