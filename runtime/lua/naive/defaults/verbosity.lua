local ui = require("naive.ui")

local activity = { command = true, tool = true, edit = true, thinking = true }
local active = { queued = true, sending = true, working = true }
local problems = { { "failed", "removed" }, { "declined", "warning" }, { "interrupted", "warning" } }

---@param count integer
---@param noun string
local function plural(count, noun)
  return ("%d %s%s"):format(count, noun, count == 1 and "" or "s")
end

local function add_counts(parts, calls, edits)
  if calls > 0 then parts[#parts + 1] = plural(calls, "tool call") end
  if edits > 0 then parts[#parts + 1] = plural(edits, "edit") end
end

---@param items Naive.TranscriptItem[]
---@param live boolean
---@param view {window: integer, width: integer}
---@return Naive.Line
local function summary(items, live, view)
  local calls, edits, statuses, current = 0, 0, {}, nil
  for _, item in ipairs(items) do
    if item.kind == "edit" then
      edits = edits + 1
    elseif item.kind ~= "thinking" then
      calls = calls + 1
    end
    statuses[item.status] = (statuses[item.status] or 0) + 1
    if item.status == "running" or not current or current.status ~= "running" then current = item end
  end
  if calls + edits == 0 then return { ui.span(current.title, "thinking") } end

  local counts = {}
  add_counts(counts, calls, edits)
  local line = { ui.span(table.concat(counts, " · "), "muted") }
  for _, problem in ipairs(problems) do
    local count = statuses[problem[1]]
    if count then line[#line + 1] = ui.span((" · %d %s"):format(count, problem[1]), problem[2]) end
  end
  if live then
    local room = view.width - 2 * naive.transcript.gutter - 2
    for _, span in ipairs(line) do room = room - naive.str.width(span.text) end
    local title = "  " .. current.title:gsub("[%s%c]+", " ")
    if room > 8 then line[#line + 1] = ui.span(naive.str.truncate(title, room), "text") end
  end
  return line
end

---@param turn Naive.TranscriptTurn
---@param item Naive.TranscriptItem
local function in_review(turn, item)
  if item.kind ~= "edit" or item.status ~= "running" then return false end
  for _, request in ipairs(turn.requests or {}) do
    if request.kind == "approval" then
      local target = type(request.data) == "table" and request.data.item
      if not target or target == item.id then return true end
    end
  end
  return false
end

---@type Naive.TranscriptProjection
local function compact(turn, view)
  local blocks = { ui.item(turn.prompt) }
  local items, pending, key = {}, {}, nil
  local function flush(last)
    local live = last and active[turn.status] or false
    if #items == 1 and items[1].kind == "thinking" and not live then
      blocks[#blocks + 1] = ui.item(items[1])
    elseif #items > 0 then
      local children = {}
      for i, item in ipairs(items) do children[i] = ui.item(item) end
      blocks[#blocks + 1] = ui.fold { key = key, summary = summary(items, live, view), children = children }
    end
    for _, item in ipairs(pending) do blocks[#blocks + 1] = ui.item(item) end
    items, pending, key = {}, {}, nil
  end
  for _, item in ipairs(turn.items) do
    if activity[item.kind] then
      key = key or "calls:" .. item.id
      local target = in_review(turn, item) and pending or items
      target[#target + 1] = item
    else
      flush(false)
      blocks[#blocks + 1] = ui.item(item)
    end
  end
  flush(true)
  return blocks
end

---@param ms integer
local function duration(ms)
  local seconds = ms // 1000
  if seconds == 0 then return "<1s" end
  if seconds < 60 then return seconds .. "s" end
  if seconds < 3600 then return ("%dm %ds"):format(seconds // 60, seconds % 60) end
  return ("%dh %dm"):format(seconds // 3600, seconds // 60 % 60)
end

local function worked_line(ms, calls, edits, width)
  local parts = { ms and "Worked for " .. duration(ms) or "Worked" }
  add_counts(parts, calls, edits)
  local room = width - 2 * naive.transcript.gutter - 2
  while #parts > 1 and naive.str.width(table.concat(parts, " · ")) > room do
    table.remove(parts)
  end
  return { ui.span(#parts[1] > room and "Worked" or table.concat(parts, " · "), "muted") }
end

---@type Naive.TranscriptProjection
local function turn_summary(turn, view)
  if active[turn.status] then return compact(turn, view) end
  if turn.status ~= "done" then return naive.transcript.views.full(turn, view) end

  local answer
  for i = #turn.items, 1, -1 do
    if turn.items[i].kind == "message" then
      answer = i
      break
    end
  end

  local blocks = { ui.item(turn.prompt) }
  local ms = turn.duration_ms
  local children, calls, edits = {}, 0, 0
  local function flush()
    if #children == 0 then return end
    blocks[#blocks + 1] = ui.fold {
      key = "worked:" .. children[1].source.id,
      summary = worked_line(ms, calls, edits, view.width),
      children = children,
    }
    children, calls, edits, ms = {}, 0, 0, nil
  end
  for i, item in ipairs(turn.items) do
    if i ~= answer and item.status == "completed" and (activity[item.kind] or item.kind == "message") then
      children[#children + 1] = ui.item(item)
      if item.kind == "edit" then edits = edits + 1 end
      if item.kind == "command" or item.kind == "tool" then calls = calls + 1 end
    else
      flush()
      blocks[#blocks + 1] = ui.item(item)
    end
  end
  flush()
  return blocks
end

---@type Naive.TranscriptProjection
local function minimal(turn)
  local blocks = { ui.item(turn.prompt) }
  for _, item in ipairs(turn.items) do
    if item.kind == "message" or item.kind == "prompt" or item.kind == "compaction" or item.status ~= "completed" then
      blocks[#blocks + 1] = ui.item(item)
    end
  end
  return blocks
end

return { compact = compact, summary = turn_summary, minimal = minimal }
