-- How a session looks in lists and previews.
local mentions = require("naive.mentions")
local ui = require("naive.ui")

local M = {}
local checkouts = require("naive.checkouts")

---@type table<Naive.Status|"waiting", Naive.Span>
M.icons = {
  saved = ui.span("·", "muted"),
  loading = ui.span("◌", "info"),
  preparing = ui.span("◌", "info"),
  new = ui.span("·", "muted"),
  error = ui.span("!", "warning"),
  needs_input = ui.span("!", "warning"),
  sending = ui.span("◌", "info"),
  waiting = ui.span("◷", "special"),
  working = ui.span("●", "info"),
  done = ui.span("✓", "accent"),
  interrupted = ui.span("■", "muted"),
}

---A checkout can need input before a turn starts.
function M.status(session)
  return checkouts.pending(session) and "needs_input" or session.status
end

---@param session Naive.Session
---@return Naive.Span
function M.icon(session)
  if session.waiting then return M.icons.waiting end
  if session.finished and not session.unread then return M.icons.saved end
  return M.icons[M.status(session)]
end

---@param session Naive.Session
---@return string
function M.title(session)
  return session.title or (session.saved and "Saved session")
    or (session.preview and mentions.summary(session.preview))
    or (naive.role ~= "daemon" and naive.tabs.shell_only(session.id) and "Shell" or "New session")
end

---@param backend string
---@return string
function M.agent(backend)
  if backend == "opencode" then return "OpenCode" end
  return backend ~= "" and (backend:gsub("^%l", string.upper)) or "Agent"
end

---@param session Naive.Session
function M.switching(session)
  return session.conversation_provider ~= nil and session.conversation_provider ~= session.provider
end

---@param session Naive.Session
function M.agent_label(session)
  local label = M.agent(session.provider)
  if M.switching(session) then
    return naive.dispatch("session.agent_label", { session = session, label = label }).label
  end
  return label
end

-- Share the same chat filter between handoffs and history tools.
function M.each_message(turn, visit)
  visit("User", turn.prompt)
  for _, item in ipairs(turn.items) do
    if item.text and item.kind == "message" then
      visit("Assistant", item.text)
    elseif item.text and item.kind == "prompt" and item.status == "completed" then
      visit("User", item.text)
    end
  end
end

-- Quote only recent chat messages. Leave tool output and reasoning behind.
---@param turns Naive.Turn[]
---@param budget? integer Maximum bytes for a cross-agent handoff.
function M.excerpt(turns, budget)
  local messages = {}
  local function append(role, text)
    messages[#messages + 1] = role .. ": " .. text
  end
  for _, turn in ipairs(turns) do M.each_message(turn, append) end
  local text = table.concat(messages, "\n")
  if budget then
    if #text <= budget then return text, false end
    -- Keep the opening request even when one long answer fills the window.
    local gap = "\n[… omitted …]\n"
    if budget < #gap + 8 then
      local first = utf8.offset(text, 0, #text - budget + 1)
      if #text - first + 1 > budget then first = utf8.offset(text, 2, first) end
      return text:sub(first), true
    end
    local cut = utf8.offset(text, 0, math.min(4097, budget // 4 + 1))
    local start = utf8.offset(text, 0, #text - budget + cut + #gap)
    return text:sub(1, cut - 1) .. gap .. text:sub(utf8.offset(text, 2, start)), true
  end
  local start = utf8.offset(text, -8000)
  if start and start > 1 then text = text:sub(start) end
  return text
end

local summary_view = { expanded = false, width = 80 }
local summary_cache = { renderers = {}, rows = {}, count = 0 }

---@param item Naive.TurnItem
---@return Naive.Line
local function summary(item)
  local render = naive.transcript.renderers[item.kind]
  if not render then return { ui.span("▸ " .. item.title, "muted") } end
  local cacheable = item.status ~= "running" and item.kind ~= "agent"
  local key
  if cacheable then
    if summary_cache.renderers[item.kind] ~= render then
      summary_cache = { renderers = { [item.kind] = render }, rows = {}, count = 0 }
    end
    key = item.id .. "\0" .. item.kind .. "\0" .. item.status .. "\0" .. item.title
    local cached = summary_cache.rows[key]
    if cached then return cached end
  end
  local ok, view = pcall(render, item, summary_view)
  local row = ok and view and view.summary or { ui.span("▸ " .. item.title, "muted") }
  if cacheable then
    if summary_cache.count >= 512 then
      summary_cache = { renderers = { [item.kind] = render }, rows = {}, count = 0 }
    end
    summary_cache.rows[key] = row
    summary_cache.count = summary_cache.count + 1
  end
  return row
end

-- A dialog renders in every frame, also while an agent writes. Formatting takes
-- most of that time, so keep the rows of recent previews and messages.
---@type {width: integer, format: string?, rows: table<string, Naive.Line[]>, count: integer}
local formatted = { width = 0, rows = {}, count = 0 }

---@param session Naive.Session
---@param width integer
---@return Naive.Lines
local function preview(session, width)
  local format = naive.transcript.formats.message
  if formatted.width ~= width or formatted.format ~= format then
    formatted = { width = width, format = format, rows = {}, count = 0 }
  end
  ---@type Naive.Line[]
  local lines = {}
  ---@param text string
  ---@param style Naive.Style
  ---@param bold? boolean
  local function add(text, style, bold)
    for line in (text:gsub("%s+$", "") .. "\n"):gmatch("(.-)\r?\n") do
      lines[#lines + 1] = { ui.span(line, style, bold) }
    end
  end
  -- Separate blocks with one empty line. Consecutive tools stay together.
  ---@type string?
  local previous
  ---@param kind string
  local function block(kind)
    if previous and (kind ~= "tool" or previous ~= "tool") then lines[#lines + 1] = "" end
    previous = kind
  end

  local turns, reason = naive.sessions.turns(session.id, { last = 4, items = 100 })
  if not turns then
    if reason and reason ~= "loading" then return { { ui.span(reason, "warning") } } end
    return { { ui.span("Loading conversation…", "muted") } }
  end
  ---@param item Naive.TranscriptItem
  ---@param text string
  local function composed(item, text)
    local compose = naive.transcript.items[item.kind]
    local function original()
      if item.kind == "prompt" then return add("❯ " .. text, "accent", true) end
      lines[#lines + 1] = summary(item)
    end
    if not compose then
      block(item.kind)
      return original()
    end
    local view = { width = width, session = session.id, text = function() return text end }
    local ok, parts = pcall(compose, item, view)
    if not ok or not parts then
      block(item.kind)
      return original()
    end
    for _, part in ipairs(parts) do
      block("tool")
      if part.kind == "fold" then
        local row = type(part.summary) == "string" and { ui.span(part.summary) } or part.summary
        lines[#lines + 1] = { ui.span("▸ ", "muted"), table.unpack(row) }
      elseif part.kind == "text" and type(part.text) == "table" then
        table.move(part.text, 1, #part.text, #lines + 1, lines)
      elseif part.kind == "text" then
        add(part.text, "text")
      else
        original()
      end
    end
  end
  for _, turn in ipairs(turns) do
    composed(turn.prompt_item, turn.prompt)
    for _, item in ipairs(turn.items) do
      if item.kind == "prompt" or item.kind == "compaction" then
        composed(item, item.text or "")
      elseif item.kind ~= "message" then
        block("tool")
        lines[#lines + 1] = summary(item)
      elseif item.text and item.text:find("%S") then
        block("message")
        if format == "markdown" then
          local rows = formatted.rows[item.text]
          if not rows then
            rows = ui.markdown(item.text, width, { tail = 500 })
            if formatted.count >= 256 then
              formatted = { width = width, format = format, rows = {}, count = 0 }
            end
            formatted.rows[item.text] = rows
            formatted.count = formatted.count + 1
          end
          table.move(rows, 1, #rows, #lines + 1, lines)
        else
          add(item.text, "text")
        end
      end
    end
    for _, request in ipairs(turn.requests or {}) do
      block("request")
      add("! " .. request.title, "warning", true)
      if request.description ~= "" then add(request.description, "text") end
    end
    if turn.error then
      block("error")
      add(turn.error, "warning")
    end
  end
  if #lines == 0 then return { { ui.span("No messages yet.", "muted") } } end
  -- Floats paint a limited number of lines, and the last ones matter here.
  return table.move(lines, math.max(1, #lines - 499), #lines, 1, {})
end

---@type table<Naive.SessionId, {revision: integer, width: integer, format: string?, lines: Naive.Lines}>
local previews = {}
local preview_count = 0

-- The end of a conversation, with each tool on one line. The result stays the
-- same table until the conversation changes.
---@param session Naive.Session
---@param size Naive.PreviewSize
---@return Naive.Lines
function M.preview(session, size)
  local id, width, revision = session.id, size.width, naive.sessions.revision(session.id)
  local format = naive.transcript.formats.message
  local cached = previews[id]
  if not cached or cached.revision ~= revision or cached.width ~= width or cached.format ~= format then
    if not cached then
      if preview_count >= 32 then
        previews = {}
        preview_count = 0
      end
      preview_count = preview_count + 1
    end
    cached = { revision = revision, width = width, format = format, lines = preview(session, width) }
    previews[id] = cached
  end
  return cached.lines
end

return M
