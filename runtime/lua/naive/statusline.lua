local git = require("naive.components.status_git")
local ui = require("naive.ui")
local defaults = {
  left = { "mode", "host", "git", "prs" },
  center = { "notice", "path" },
  right = { "panel", "position", "pending", "terminals", "activity", "running", "context" },
  separators = "powerline",
}
local zones = { "left", "center", "right" }
local registry, config = {}, {}
local M = { components = require("naive.statusline.components") }

local function spec(item)
  if type(item) == "string" then
    return assert(registry[item], "Unknown statusline component: " .. item)
  end
  if type(item) == "function" then
    return { render = item }
  end
  assert(type(item) == "table" and type(item.render) == "function", "Expected a statusline renderer")
  return item
end

function M.register(name, item)
  registry[name] = spec(item)
  ui.redraw()
end

local function configure(opts)
  for _, zone in ipairs(zones) do
    config[zone] = { table.unpack(opts[zone] or defaults[zone]) }
  end
  local sep = opts.separators or defaults.separators
  assert(sep == "powerline" or sep == "none" or type(sep) == "table", "Invalid statusline separators")
  config.separators = sep
end

function M.setup(opts)
  configure(opts or {})
  ui.redraw()
end

function M.add(zone, item, opts)
  assert(zone == "left" or zone == "center" or zone == "right", "Invalid statusline zone")
  opts = opts or {}
  local items = config[zone]
  if opts.priority then
    item = { item = item, priority = opts.priority }
  end
  table.insert(items, opts.index or #items + 1, item)
  ui.redraw()
end

local function separators()
  if type(config.separators) == "table" then
    return config.separators
  end
  if config.separators == "none" then
    return {}
  end
  return { item = " · ", edge = naive.g.statusline_icons ~= false and "" or "" }
end

local function measure(spans)
  local width = 0
  for _, span in ipairs(spans) do
    width = width + naive.str.width(span.text)
  end
  return width
end

local function arrange(items, sep, line, fill)
  local width, previous = 0, nil
  local function append(text, style, background)
    if not text or text == "" then
      return
    end
    if not line then
      if not sep.widths[text] then
        sep.widths[text] = naive.str.width(text)
      end
      width = width + sep.widths[text]
    else
      local span = ui.span(text, style)
      span.background = background
      line[#line + 1] = span
    end
  end
  local function close_section(next_zone)
    if previous and previous.section == "git" then
      append(" ", nil, "statusline.git")
      append(sep.edge, "statusline.git.edge")
    end
    if previous and previous.zone == "left" and next_zone ~= "left" then
      append(sep.left, "muted")
    end
  end
  for _, item in ipairs(items) do
    if item.spans then
      local background = item.section == "git" and "statusline.git" or nil
      if previous and previous.zone == item.zone and previous.section == item.section then
        append(sep.item or " ", "muted", background)
      else
        close_section(item.zone)
        if item.zone == "right" and (not previous or previous.zone ~= "right") then
          if previous then
            append(sep.gap)
          end
          append(fill)
          if sep.right and sep.right ~= "" then
            append(sep.right, "muted")
            append(" ")
          end
        elseif previous and (previous.section ~= "mode" or not background) then
          append(previous.section == "mode" and "  " or sep.gap)
        end
        if background then
          append(" ", nil, background)
        end
      end
      width = width + item.width
      if line then
        for _, span in ipairs(item.spans) do
          if background and not span.background then
            local copy = {}
            for k, v in pairs(span) do
              copy[k] = v
            end
            copy.background = background
            span = copy
          end
          line[#line + 1] = span
        end
      end
      previous = item
    end
  end
  close_section()
  if previous and previous.zone == "right" then
    append(" ")
  end
  return width
end

local function render(entries, ctx, width)
  local items, ranked = {}, {}
  local sep = setmetatable({ widths = {}, gap = width <= 40 and " " or "  " }, { __index = separators() })
  for _, entry in ipairs(entries) do
    local component = entry.spec
    if not component.cond or component.cond(ctx) then
      local spans, priority = component.render(ctx)
      if spans and spans[1] then
        local item = {
          zone = entry.zone,
          section = component.section,
          order = #items + 1,
          priority = entry.priority or priority or component.priority or 50,
          truncate = component.truncate,
          variants = spans[1].text and { spans } or spans,
        }
        items[#items + 1], ranked[#ranked + 1] = item, item
      end
    end
  end
  table.sort(ranked, function(a, b)
    if a.priority == b.priority then
      return a.order < b.order
    end
    return a.priority > b.priority
  end)
  local remaining = width
  for _, item in ipairs(ranked) do
    item.spans, item.width = {}, 0
    local room = width - arrange(items, sep)
    item.spans = nil
    if item.truncate then
      local span = item.variants[1][1]
      local minimum = math.min(naive.str.width(span.text), item.truncate.min)
      if room > 0 and (room >= minimum or item.truncate.required) then
        item.full = span.text
        span.text = naive.str.truncate(item.full, math.min(minimum, room), item.truncate.from)
        item.spans, item.width = { span }, naive.str.width(span.text)
      end
    else
      for _, spans in ipairs(item.variants) do
        local size = measure(spans)
        if size <= room then
          item.spans, item.width = spans, size
          break
        end
      end
    end
    if item.spans then
      remaining = room - item.width
    end
  end
  for _, item in ipairs(ranked) do
    if item.full and remaining > 0 then
      local span = item.spans[1]
      span.text = naive.str.truncate(item.full, item.width + remaining, item.truncate.from)
      remaining = remaining + item.width - naive.str.width(span.text)
    end
  end
  local line = { background = "panel" }
  arrange(items, sep, line, string.rep(" ", remaining))
  return { line }
end

local priorities = {
  mode = 100,
  notice = 99,
  host = 98,
  pending = 95,
  path = 85,
  position = 80,
  activity = 70,
  terminals = 75,
  git = 60,
  prs = 55,
  panel = 50,
  running = 40,
  context = 30,
}
local truncation = {
  path = { min = 6, from = "start" },
  host = { min = 8 },
  notice = { min = 6, required = true },
}
for name, priority in pairs(priorities) do
  registry[name] = {
    render = M.components[name],
    priority = priority,
    truncate = truncation[name],
    section = name == "mode" and "mode" or (name == "git" or name == "host" or name == "prs") and "git" or nil,
  }
end
configure {}

function M.render(ctx, scope, header)
  local entries = {}
  local frame = setmetatable({ scope = scope, header = header }, { __index = ctx })
  local s = ctx.session
  for _, zone in ipairs(zones) do
    for _, item in ipairs(config[zone]) do
      local override = type(item) == "table" and item.item
      local component = spec(override or item)
      entries[#entries + 1] = { zone = zone, spec = component, priority = override and item.priority }
      if
        component.render == M.components.git
        and s
        and s.ready
        and naive.g.statusline_git ~= false
        and ctx.width >= 54
        and not frame.repo
        and (not component.cond or component.cond(frame))
      then
        frame.repo = git(s.cwd, s.host)
      end
    end
  end
  return ui.text(function(width)
    frame.width, frame.notice, frame.panel = width, naive.notice(), naive.panels.current()
    frame.terminal = nil
    if frame.panel and frame.panel.terminal_id then
      for _, terminal in ipairs(ctx.terminals) do
        if terminal.id == frame.panel.terminal_id then
          frame.terminal = terminal
          break
        end
      end
    end
    return render(entries, frame, width)
  end, { height = 1 })
end

return M
