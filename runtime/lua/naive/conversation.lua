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
function M.icon(session) return M.icons[session.status] end

---@param session Naive.Session
---@return string
function M.title(session)
  return session.title or (session.saved and "Saved session")
    or session.preview or "New session"
end

---@param backend string
---@return string
function M.agent(backend)
  return backend ~= "" and (backend:gsub("^%l", string.upper)) or "Agent"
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

-- The end of a conversation, with each tool on one line.
---@param session Naive.Session
---@param size Naive.PreviewSize
---@return Naive.Lines
function M.preview(session, size)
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

  local turns, reason = naive.sessions.turns(session.id, { last = 4 })
  if not turns then
    if reason and reason ~= "loading" then return { { ui.span(reason, "warning") } } end
    return { { ui.span("Loading conversation…", "muted") } }
  end
  for _, turn in ipairs(turns) do
    block("prompt")
    add("❯ " .. turn.prompt, "accent", true)
    for _, item in ipairs(turn.items) do
      if item.kind == "prompt" then
        block("prompt")
        add("❯ " .. (item.text or ""), "accent", true)
      elseif item.kind ~= "message" then
        block("tool")
        lines[#lines + 1] = summary(item)
      elseif item.text and item.text:find("%S") then
        block("message")
        if naive.transcript.formats.message == "markdown" then
          local rows = ui.markdown(item.text, size.width)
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

return M
