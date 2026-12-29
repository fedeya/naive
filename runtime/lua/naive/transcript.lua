local ui = require("naive.ui")
local links = require("naive.links")
local link_target = require("naive.link_target")
local images = require("naive.images")
local video = require("naive.video")

local function on_click(value)
  local key = value:match("^image:(%x+)$")
  if key then return images.open(key) end
  return links.open(value)
end

local versions = setmetatable({}, { __mode = "k" })
local serial = 0
local invalidators = setmetatable({}, { __mode = "k" })
local function invalidate()
  for _, cancel in pairs(invalidators) do cancel() end
  versions = setmetatable({}, { __mode = "k" })
end

---@type table<string, Naive.TranscriptRenderer>
local renderers = {}

---@param kind string
---@param render Naive.TranscriptRenderer
---@return Naive.TranscriptRenderer?
local function register(kind, render)
  assert(type(kind) == "string" and kind ~= "" and kind ~= "message", "expected a tool kind")
  assert(type(render) == "function", "expected a transcript renderer")
  local previous = renderers[kind]
  renderers[kind] = render
  invalidate()
  return previous
end

---@type table<Naive.ItemStatus, Naive.Style>
local colors = {
  running = "info", completed = "muted", failed = "removed",
  declined = "warning", interrupted = "warning",
}

---@type Naive.TranscriptRenderer
local function tool(item, view)
  local color = colors[item.status]
  local data = type(item.data) == "table" and item.data or {}
  local label, title = item.title:match("^(%S+  +)(.*)$")
  label, title = label or "", title or item.title
  local command = view.expanded and type(data.command) == "string"
  if command then title = data.command end
  title = title:gsub("%c", " ")

  local status = item.status == "completed" and "" or item.status
  if type(data.exit_code) == "number" and data.exit_code ~= 0 then
    status = "exit " .. data.exit_code
  end
  local detail = ""
  if type(data.duration_ms) == "number" and data.duration_ms >= 0 then
    local ms = data.duration_ms
    detail = ms < 1000 and ("%dms"):format(ms) or ("%.1fs"):format(ms / 1000)
  end
  local thumbnail = data.thumbnail
  if type(thumbnail) == "table" and type(thumbnail.width) == "number" and type(thumbnail.height) == "number" then
    detail = ("%d×%d"):format(thumbnail.width, thumbnail.height)
  end
  local width = naive.str.width
  local room = (view.columns or view.width) - 2
  if room < width(label) + width(status) + 6 then label = "" end
  room = room - width(label)
  if room < width(detail) + width(status) + 12 then detail = "" end
  local suffix = detail
  if status ~= "" then suffix = suffix == "" and status or suffix .. " · " .. status end
  local available = room - (suffix == "" and 0 or width(suffix) + 2)
  title = naive.str.truncate(title, math.max(0, available), label:match("^Read ") and not command and "start" or nil)
  local line = { ui.span(view.expanded and "▾ " or "▸ ", color) }
  if label ~= "" then line[#line + 1] = ui.span(label, "tool.name", true) end
  if command and title ~= "" then
    for _, span in ipairs(naive.syntax.highlight(title, "sh")[1]) do line[#line + 1] = span end
  else
    line[#line + 1] = ui.span(title, view.expanded and "text" or "muted")
  end
  if suffix ~= "" then
    local gap = math.max(0, room - width(title) - width(suffix))
    line[#line + 1] = ui.span(string.rep(" ", gap) .. suffix, color)
  end
  return { summary = line }
end

register("command", tool)
register("tool", tool)
register("agent", function(item, view)
  local agent = type(item.data) == "table" and item.data.agent
  if type(agent) == "table" and colors[agent.status] then item.status = agent.status end
  return tool(item, view)
end)
register("edit", tool)
register("thinking", function(item, view)
  local title = item.status == "interrupted" and "Thinking interrupted" or item.title
  local icon = item.foldable and (view.expanded and "▾ " or "▸ ") or "· "
  return { summary = { ui.span(icon .. title, "thinking") } }
end)

---@type table<string, Naive.TextFormat>
local formats = { message = "markdown", thinking = "markdown", edit = "diff" }

---@type table<string, Naive.BodyRenderer>
local bodies = {}

---@param path string?
local function code(path)
  return { format = "code", language = type(path) == "string" and path:match("%.([%w]+)$") or "" }
end

local function session_cwd(view)
  if not (view and view.session and naive.sessions and naive.sessions.list) then return nil end
  local session = naive.sessions.list({ id = view.session })[1]
  return session and session.cwd or nil
end

local function markdown_url_at(text, offset)
  if type(text) ~= "string" or type(offset) ~= "number" or offset < 1 or offset > #text then return nil end
  if text:sub(offset, offset) == ")" then
    local depth, i, quote = 0, offset - 1, nil
    while i >= 1 do
      local ch = text:sub(i, i)
      local escaped = i > 1 and text:sub(i - 1, i - 1) == "\\"
      if quote then
        if ch == quote and not escaped then quote = nil end
      elseif (ch == '"' or ch == "'") and not escaped and text:sub(i + 1, offset - 1):match("^%s*$") then
        quote = ch
      elseif ch == ")" and not escaped then
        depth = depth + 1
      elseif ch == "(" and not escaped then
        if depth == 0 then
          local inner = text:sub(i + 1, offset - 1):match("^%s*(.-)%s*$")
          local angled = inner:match("^<([^>\r\n]*)>")
          if angled then return angled end
          return inner:match("^(%S+)")
        end
        depth = depth - 1
      end
      i = i - 1
    end
  elseif text:sub(offset, offset) == "]" then
    local open = text:sub(1, offset - 1):match(".*()%[")
    if not open then return nil end
    local label = text:sub(open + 1, offset - 1)
    if label == "" and open > 1 and text:sub(open - 1, open - 1) == "]" then
      local prev = text:sub(1, open - 2):match(".*()%[")
      label = prev and text:sub(prev + 1, open - 2) or ""
    end
    label = label:gsub("%s+", " "):match("^%s*(.-)%s*$"):lower()
    if label == "" then return nil end
    for def_label, dest in ("\n" .. text):gmatch("\n%s*%[([^%]\r\n]+)%]%s*:%s*([^\r\n]+)") do
      if def_label:gsub("%s+", " "):match("^%s*(.-)%s*$"):lower() == label then
        local angled = dest:match("^<([^>\r\n]*)>")
        return angled or dest:match("^(%S+)")
      end
    end
  end
end

local function media_source(path, cwd)
  if type(path) ~= "string" or path == "" then return nil end
  if path:sub(1, 2) == "./" then
    path = cwd and (cwd .. "/" .. path:sub(3)) or nil
  elseif path:sub(1, 1) ~= "/" then
    path = cwd and (cwd .. "/" .. path) or nil
  end
  if not path or path:lower():match("^https?://") then return nil end
  local ext = path:lower():match("%.([a-z0-9]+)$")
  return video.supports(ext) and { path = path, video = true } or { path = path }
end

local function image(thumbnail, view, fallback)
  if not (view.expanded or view.live_preview) then return nil end
  thumbnail = images.resolve(thumbnail, fallback)
  if not thumbnail then return nil end
  return {
    format = "image", thumbnail = thumbnail, value = images.action(thumbnail),
    columns = 48, rows = 10,
  }
end

function bodies.message(item, view)
  if formats.message == "markdown" and type(item.data) == "table" and item.data.images then
    local previews, cwd, cwd_loaded, raw = {}, nil, false, nil
    local function get_cwd()
      if not cwd_loaded then
        cwd_loaded = true
        cwd = session_cwd(view)
      end
      return cwd
    end
    for _, entry in ipairs(item.data.images) do
      local fallback
      if type(entry.video) == "string" then
        fallback = { path = entry.video, video = true }
      elseif type(entry.path) == "string" then
        fallback = media_source(entry.path, get_cwd())
      else
        local url = type(entry.url) == "string" and entry.url or nil
        if not url and entry.offset and view and view.text then
          raw = raw or view.text()
          url = markdown_url_at(raw, entry.offset)
        end
        local path = url and link_target(url, true)
        if path and not path:lower():match("^https?://") then
          fallback = media_source(path, get_cwd())
        end
      end
      local thumbnail = images.resolve(entry.thumbnail, fallback)
      if thumbnail then
        previews[#previews + 1] = {
          offset = entry.offset, url = entry.url, thumbnail = thumbnail, value = entry.video or images.action(thumbnail),
        }
      end
    end
    return { format = "markdown", images = previews, columns = 88, rows = 22 }
  end
end

function bodies.command(item, view)
  if formats.command then return nil end
  local data = type(item.data) == "table" and item.data or {}
  if type(data.thumbnail) == "table" and item.status == "completed" then return image(data.thumbnail, view) end
  local actions = data.actions
  local action = type(actions) == "table" and #actions == 1 and actions[1]
  if type(action) == "table" then
    if action.type == "read" then return code(action.path or action.name) end
    if action.type == "search" then return { format = "search" } end
  end
  return { format = "shell" }
end

function bodies.tool(item, view)
  if formats.tool then return nil end
  local data = type(item.data) == "table" and item.data or {}
  if type(data.thumbnail) == "table" and item.status == "completed" then
    local path = type(data.path) == "string" and data.path
      or type(data.input) == "table" and type(data.input.file_path) == "string" and data.input.file_path
    local fallback = path and media_source(path, session_cwd(view)) or nil
    return image(data.thumbnail, view, fallback)
  end
  if data.tool == "Read" then return code((data.input or {}).file_path) end
  if data.tool == "Grep" then return { format = "search" } end
end

---@type table<string, Naive.ItemRenderer>
local items = {}

---@type table<string, Naive.ItemRenderer>
local origins = {}

local function columns(view)
  return math.max(1, view.width - 2 * naive.transcript.gutter)
end

local function separator(key, line, width)
  local room = width
  for _, span in ipairs(line) do room = room - naive.str.width(span.text) end
  if room >= 2 then
    local pad = room >= 12 and "  " or " "
    local left = room // 2
    table.insert(line, 1, ui.span(string.rep("─", left - #pad) .. pad, "border"))
    line[#line + 1] = ui.span(pad .. string.rep("─", room - left - #pad), "border")
  end
  return ui.text({ line }, { key = key })
end

function items.compaction(item, view)
  local width = columns(view)
  local label = width < naive.str.width(item.title) and "Compacted" or item.title
  local line = { ui.span(naive.str.truncate(label, width), "special") }
  return { separator("compaction", line, width) }
end

function items.prompt(item, view)
  local data = type(item.data) == "table" and item.data
  if not data then return end
  local origin = data.origin
  local render = origin and origins[origin.kind]
  if item.status ~= "running" and item.status ~= "completed" then return end
  local blocks = render and render(item, view)
  if data.previous_provider and data.provider and data.previous_provider ~= data.provider then
    local agent = require("naive.conversation").agent
    local width = columns(view)
    local from, to = agent(data.previous_provider), agent(data.provider)
    local line = {}
    if width >= 7 then
      local room = width - 3
      local left = math.max(room // 2, room - naive.str.width(to))
      from = naive.str.truncate(from, left)
      to = naive.str.truncate(to, room - naive.str.width(from))
      line = {
        ui.span(from, "agent." .. data.previous_provider),
        ui.span(" → ", "muted"),
        ui.span(to, "agent." .. data.provider),
      }
    else
      line = { ui.span(naive.str.truncate(to, width), "agent." .. data.provider) }
    end
    local result = { separator("naive.handoff", line, width) }
    blocks = blocks or { ui.item(item) }
    return table.move(blocks, 1, #blocks, 2, result)
  end
  return blocks
end

local blocks = {
  prompt = {
    background = "prompt", prefix = ui.span("› ", "muted", true),
    margin = 1, padding = 1, top = 1, bottom = 1, before = 1, after = 1,
  },
  message = { margin = 2, before = 1, after = 1 },
}

---@type Naive.Line[]
local frames = {}
for i, dot in ipairs({ "⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏" }) do
  frames[i] = { ui.span(dot, "accent") }
end

---@type Naive.TranscriptProjection
local function render(turn)
  local blocks = { ui.item(turn.prompt) }
  for _, item in ipairs(turn.items) do blocks[#blocks + 1] = ui.item(item) end
  return blocks
end

local function version(fn)
  if not versions[fn] then
    serial = serial + 1
    versions[fn] = serial
  end
  return versions[fn], fn ~= render
end

local views = require("naive.defaults.verbosity")
views.full = render

return {
  _invalidators = invalidators, _tool = tool, views = views, actions = links.actions, on_click = on_click,
  render = render, invalidate = invalidate, _version = version,
  register = register, renderers = renderers, formats = formats, bodies = bodies,
  items = items, origins = origins, blocks = blocks, markdown = {}, gutter = 2,
  _validate = function()
    local spinner = naive.transcript.spinner
    if spinner then
      assert(math.type(spinner.interval) == "integer" and spinner.interval >= 16
        and type(spinner.frames) == "table" and #spinner.frames > 0,
        "A spinner needs at least one frame and an interval of at least 16 ms")
    end
  end,
  spinner = { interval = 90, frames = frames },
  progress = {
    sending = { ui.span("Sending…", "muted") },
    handoff = { ui.span("Handing off…", "muted") },
    connecting = { ui.span("Connecting…", "muted") },
    resuming = { ui.span("Resuming…", "muted") },
    working = { ui.span("Working…", "muted") },
    reconnecting = { ui.span("Reconnecting…", "muted") },
    retrying = { ui.span("Retrying…", "muted") },
    compacting = { ui.span("Compacting…", "muted") },
  },
}
