local ui = require("naive.ui")

local activity = { command = true, tool = true, edit = true, thinking = true }
local active = { queued = true, sending = true, working = true }
local problems = { { "failed", "removed" }, { "declined", "warning" }, { "interrupted", "warning" } }

---@param count integer
---@param noun string
local function plural(count, noun)
  return ("%d %s%s"):format(count, noun, count == 1 and "" or "s")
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
  if calls > 0 then counts[#counts + 1] = plural(calls, "tool call") end
  if edits > 0 then counts[#counts + 1] = plural(edits, "edit") end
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
  local children
  for i, item in ipairs(turn.items) do
    if i ~= answer and item.status == "completed" and (activity[item.kind] or item.kind == "message") then
      if not children then
        children = {}
        blocks[#blocks + 1] = ui.fold {
          key = "worked:" .. item.id, summary = { ui.span("Worked", "muted") }, children = children,
        }
      end
      children[#children + 1] = ui.item(item)
    else
      children = nil
      blocks[#blocks + 1] = ui.item(item)
    end
  end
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
