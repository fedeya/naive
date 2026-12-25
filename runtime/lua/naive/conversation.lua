-- How a session looks in lists and previews.
local ui = require("naive.ui")

local M = {}

---@type table<Naive.Status, Naive.Span>
M.icons = {
  saved = ui.span("·", "muted"),
  loading = ui.span("◌", "info"),
  preparing = ui.span("◌", "info"),
  new = ui.span("·", "muted"),
  error = ui.span("!", "warning"),
  needs_input = ui.span("!", "warning"),
  sending = ui.span("◌", "info"),
  working = ui.span("●", "info"),
  done = ui.span("✓", "accent"),
  interrupted = ui.span("■", "muted"),
}

---@param session Naive.Session
---@return Naive.Span
function M.icon(session)
  if session.finished and not session.unread then return M.icons.saved end
  return M.icons[session.status]
end

---@param session Naive.Session
---@return string
function M.title(session)
  return session.title or (session.saved and "Saved session")
    or session.preview or (naive.tabs.shell_only(session.id) and "Shell" or "New session")
end

---@param backend string
---@return string
function M.agent(backend)
  if backend == "opencode" then return "OpenCode" end
  return backend ~= "" and (backend:gsub("^%l", string.upper)) or "Agent"
end

---@param session Naive.Session
function M.agent_label(session)
  local label = M.agent(session.provider)
  if session.conversation_provider and session.conversation_provider ~= session.provider then
    label = M.agent(session.conversation_provider) .. " → " .. label
    return naive.dispatch("session.agent_label", { session = session, label = label }).label
  end
  return label
end

---A directory as the status line and headers show it, with the home directory as `~`.
---@param directory string
---@return string
function M.path(directory)
  local home = os.getenv("HOME")
  if home and home ~= "" and home ~= "/" then
    if directory == home then return "~" end
    if directory:sub(1, #home + 1) == home .. "/" then return "~" .. directory:sub(#home + 1) end
  end
  return directory
end

---How long ago something happened, as in `3d`. Empty when the time is unknown.
---@param seconds? integer Unix seconds.
---@return string
function M.ago(seconds)
  if not seconds or seconds <= 0 then return "" end
  local elapsed = math.max(0, os.time() - seconds)
  if elapsed < 3600 then return ("%dm"):format(elapsed // 60) end
  if elapsed < 86400 then return ("%dh"):format(elapsed // 3600) end
  return ("%dd"):format(elapsed // 86400)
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

---@param item Naive.TurnItem
---@return Naive.Line
local function summary(item)
  local render = naive.transcript.renderers[item.kind]
  if render then
    local ok, view = pcall(render, item, { expanded = false, width = 80 })
    if ok and view.summary then return view.summary end
  end
  return { ui.span("▸ " .. item.title, "muted") }
end

-- A dialog renders in every frame, also while an agent writes. Formatting takes
-- most of that time, so keep the rows of the replies in the latest preview.
---@type {width: integer, format: string?, rows: table<string, Naive.Line[]>}
local formatted = { width = 0, rows = {} }

---@param session Naive.Session
---@param width integer
---@return Naive.Lines
local function preview(session, width)
  local format = naive.transcript.formats.message
  local known = formatted.width == width and formatted.format == format and formatted.rows or {}
  formatted = { width = width, format = format, rows = {} }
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
  local function prompt(item, text)
    local compose = naive.transcript.items.prompt
    local view = { width = width, session = session.id, text = function() return text end }
    local ok, parts = pcall(compose or function() end, item, view)
    if not ok or not parts then
      block("prompt")
      return add("❯ " .. text, "accent", true)
    end
    for _, part in ipairs(parts) do
      block("tool")
      if part.kind == "fold" then
        local row = type(part.summary) == "string" and { ui.span(part.summary) } or part.summary
        lines[#lines + 1] = { ui.span("▸ ", "muted"), table.unpack(row) }
      elseif part.kind == "text" then
        add(part.text, "text")
      else
        add("❯ " .. text, "accent", true)
      end
    end
  end
  for _, turn in ipairs(turns) do
    prompt(turn.prompt_item, turn.prompt)
    for _, item in ipairs(turn.items) do
      if item.kind == "prompt" then
        prompt(item, item.text or "")
      elseif item.kind ~= "message" then
        block("tool")
        lines[#lines + 1] = summary(item)
      elseif item.text and item.text:find("%S") then
        block("message")
        if format == "markdown" then
          local rows = known[item.text] or ui.markdown(item.text, width)
          formatted.rows[item.text] = rows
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

---@type {id: Naive.SessionId, revision: integer, width: integer, lines: Naive.Lines}?
local latest

-- The end of a conversation, with each tool on one line. The result stays the
-- same table until the conversation changes.
---@param session Naive.Session
---@param size Naive.PreviewSize
---@return Naive.Lines
function M.preview(session, size)
  local id, width, revision = session.id, size.width, naive.sessions.revision(session.id)
  if not latest or latest.id ~= id or latest.revision ~= revision or latest.width ~= width then
    latest = { id = id, revision = revision, width = width, lines = preview(session, width) }
  end
  return latest.lines
end

return M
