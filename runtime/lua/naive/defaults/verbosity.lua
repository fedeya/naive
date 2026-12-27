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

local function work(item, before_reply)
  if item.status == "failed" then
    return before_reply and (item.kind == "command" or item.kind == "tool" or item.kind == "edit")
  end
  return item.status == "completed" and (activity[item.kind] or item.kind == "message" or item.kind == "agent")
end

local function coordination(turn, answer)
  if turn.notice or turn.error or turn.prompt.status ~= "completed" then return end
  if turn.items[answer].status ~= "completed" or (turn.requests and #turn.requests > 0) then return end
  local data = turn.prompt.data
  if type(data) ~= "table" or data.previous_provider then return end
  local origin = data.origin
  if type(origin) ~= "table" or (origin.kind ~= "naive.results" and origin.kind ~= "naive.messages") then return end
  local agents = type(origin.data) == "table" and origin.data.agents
  if type(agents) ~= "table" or #agents == 0 then return end
  for _, agent in ipairs(agents) do
    if type(agent) ~= "table" or agent.background then return end
    if origin.kind == "naive.results" and agent.status ~= "completed" then return end
  end
  for i = 1, answer - 1 do
    local item = turn.items[i]
    if not work(item, true) then return end
  end
  return true
end

local function totals(counts, item)
  if item.status == "failed" then counts.errors = (counts.errors or 0) + 1 end
  if item.kind == "edit" then counts.edits = counts.edits + 1 end
  if item.kind == "command" or item.kind == "tool" then counts.calls = counts.calls + 1 end
  if item.kind == "agent" then counts.agents = counts.agents + 1 end
end

local function worked_line(counts, width)
  local label = "Worked"
  if counts.ms and (not counts.estimated or counts.ms > 0) then
    label = "Worked for " .. (counts.estimated and "~" or "") .. duration(counts.ms)
  end
  local parts = { label }
  if counts.updates then parts[#parts + 1] = plural(counts.updates, "agent update") end
  add_counts(parts, counts.calls, counts.edits)
  if counts.agents > 0 then parts[#parts + 1] = plural(counts.agents, "delegation") end
  local room = width - 2 * naive.transcript.gutter - 2
  local warning
  if counts.errors then
    local label = " · " .. plural(counts.errors, "error")
    local remaining = room - naive.str.width(label)
    if remaining >= #"Worked" then
      room = remaining
      warning = ui.span(label, "warning")
    end
  end
  while #parts > 1 and naive.str.width(table.concat(parts, " · ")) > room do
    table.remove(parts)
  end
  return { ui.span(#parts[1] > room and "Worked" or table.concat(parts, " · "), "muted"), warning }
end

local function last_answer(turn)
  for i = #turn.items, 1, -1 do
    if turn.items[i].kind == "message" then return i end
  end
end

local function add_time(counts, turn, reply)
  if not counts.ms then return end
  local ms = turn.duration_ms
  if not ms and reply and type(reply.data) == "table" then
    local elapsed = reply.data.turn_elapsed_ms
    if math.type(elapsed) == "integer" and elapsed >= 0 then
      ms, counts.estimated = elapsed, true
    end
  end
  counts.ms = ms and counts.ms + ms
end

local function updates(turns, view)
  local counts = { ms = 0, calls = 0, edits = 0, agents = 0, updates = #turns }
  for _, turn in ipairs(turns) do
    add_time(counts, turn, turn.items[#turn.items])
    for _, item in ipairs(turn.items) do
      totals(counts, item)
    end
  end
  return worked_line(counts, view.width)
end

---@type Naive.TranscriptProjection
local function turn_summary(turn, view)
  if active[turn.status] then return compact(turn, view) end
  if turn.status ~= "done" then return naive.transcript.views.full(turn, view) end

  local answer = last_answer(turn)
  local replied = answer and turn.items[answer].status == "completed" and not turn.error
  local blocks = { ui.item(turn.prompt) }
  if answer == #turn.items and coordination(turn, answer) then
    for i = 1, answer - 1 do blocks[#blocks + 1] = ui.item(turn.items[i]) end
    return {
      ui.fold { key = "coordination", children = blocks, summary = updates({ turn }, view), series = updates },
      ui.item(turn.items[answer]),
    }
  end
  local children, counts = {}, { calls = 0, edits = 0, agents = 0, ms = 0 }
  add_time(counts, turn, replied and turn.items[answer])
  local function flush()
    if #children == 0 then return end
    blocks[#blocks + 1] = ui.fold {
      key = "worked:" .. children[1].source.id,
      summary = worked_line(counts, view.width),
      children = children,
    }
    children, counts = {}, { calls = 0, edits = 0, agents = 0 }
  end
  for i, item in ipairs(turn.items) do
    if i ~= answer and work(item, replied and i < answer) then
      children[#children + 1] = ui.item(item)
      totals(counts, item)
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
