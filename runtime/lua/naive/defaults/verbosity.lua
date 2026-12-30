local ui = require("naive.ui")

local activity = { command = true, tool = true, edit = true, thinking = true }
local active = { queued = true, sending = true, working = true }
local problems = { { "failed", "removed" }, { "declined", "warning" }, { "interrupted", "warning" } }
local legacy_continuations = { ["naive.results"] = true, ["naive.messages"] = true, ["naive.move"] = true }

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

---@param item Naive.TranscriptItem
---@return Naive.Origin?
local function prompt_origin(item)
  local data = type(item.data) == "table" and item.data
  if not data or data.previous_provider then return nil end
  local origin = data.origin
  return type(origin) == "table" and origin or nil
end

---@param item Naive.TranscriptItem
local function continuation_prompt(item)
  if item.status ~= "completed" then return false end
  local origin = prompt_origin(item)
  if not origin then return false end
  local continues = origin.continues == true or (origin.continues == nil and legacy_continuations[origin.kind] == true)
  if not continues then return false end
  local data = type(origin.data) == "table" and origin.data or nil
  if origin.kind == "naive.move" and data and data.failed then return false end
  local agents = data and data.agents
  if origin.kind == "naive.results" then
    if type(agents) ~= "table" or #agents == 0 then return false end
    for _, agent in ipairs(agents) do
      if type(agent) ~= "table" or agent.background or agent.status ~= "completed" then return false end
    end
  elseif type(agents) == "table" then
    for _, agent in ipairs(agents) do
      if type(agent) == "table" and agent.background then return false end
    end
  end
  return true
end

---@param item Naive.TranscriptItem
local function agent_update(item)
  local origin = prompt_origin(item)
  if not origin then return false end
  if origin.kind == "naive.results" or origin.kind == "naive.messages" then return true end
  local agents = type(origin.data) == "table" and origin.data.agents
  return type(agents) == "table" and #agents > 0
end

---@param turn Naive.TranscriptTurn
local function clean_turn(turn)
  return turn.status == "done"
    and not turn.error
    and not turn.notice
    and turn.prompt.status == "completed"
    and not (turn.requests and #turn.requests > 0)
end

---@param item Naive.TranscriptItem
local function human_steer(item)
  return item.kind == "prompt" and not continuation_prompt(item)
end

---@param turn Naive.TranscriptTurn
local function last_human_steer(turn)
  for i = #turn.items, 1, -1 do
    if human_steer(turn.items[i]) then return i end
  end
end

---@param prev Naive.TranscriptTurn
---@param next_turn Naive.TranscriptTurn
local function yielded(prev, next_turn)
  local origin = prompt_origin(next_turn.prompt)
  if not origin then return false end
  local steer = last_human_steer(prev)
  if not steer and type(prev.uuid) == "string" and prev.uuid ~= "" then
    if origin.source_turn == prev.uuid then return true end
    for _, uuid in ipairs(type(origin.source_turns) == "table" and origin.source_turns or {}) do
      if uuid == prev.uuid then return true end
    end
  end
  local sessions
  local agents = type(origin.data) == "table" and origin.data.agents
  if type(agents) == "table" then
    for _, agent in ipairs(agents) do
      if type(agent) == "table" and type(agent.session) == "string" then
        sessions = sessions or {}
        sessions[agent.session] = true
      end
    end
  end
  for i = (steer or 0) + 1, #prev.items do
    local item = prev.items[i]
    local data = type(item.data) == "table" and item.data
    if sessions and data and type(data.agent) == "table" and sessions[data.agent.session] then return true end
    if origin.kind == "naive.move" and item.kind == "tool" and data and type(data.tool) == "string" then
      if data.tool:gsub("^mcp__naive__", ""):gsub("^naive_", "") == "move_to_worktree" then return true end
    end
  end
  return false
end

---@param prev Naive.TranscriptTurn
---@param next_turn Naive.TranscriptTurn
local function join_summary(prev, next_turn)
  if not clean_turn(prev) or not clean_turn(next_turn) then return false end
  if not continuation_prompt(next_turn.prompt) or #next_turn.items == 0 then return false end
  if continuation_prompt(prev.prompt) and not last_human_steer(prev) then return #prev.items > 0 end
  return yielded(prev, next_turn)
end

---@param item Naive.TranscriptItem
local function hard_barrier(item)
  if item.kind == "compaction" or human_steer(item) then return true end
  return item.status ~= "completed" and item.status ~= "failed"
end

---@param counts table
---@param item Naive.TranscriptItem
---@param is_update? boolean
local function totals(counts, item, is_update)
  if is_update then
    counts.updates = (counts.updates or 0) + 1
    return
  end
  if item.status == "failed" then counts.errors = (counts.errors or 0) + 1 end
  if item.kind == "edit" then
    counts.edits = counts.edits + 1
  elseif item.kind == "agent" then
    counts.agents = counts.agents + 1
  elseif item.kind ~= "thinking" and item.kind ~= "message" and item.kind ~= "prompt" then
    counts.calls = counts.calls + 1
  end
end

local function worked_line(counts, width)
  local label = "Worked"
  if counts.ms and (not counts.estimated or counts.ms > 0) then
    label = "Worked for " .. (counts.estimated and "~" or "") .. duration(counts.ms)
  end
  local parts = { label }
  if counts.updates and counts.updates > 0 then parts[#parts + 1] = plural(counts.updates, "agent update") end
  add_counts(parts, counts.calls, counts.edits)
  if counts.agents > 0 then parts[#parts + 1] = plural(counts.agents, "delegation") end
  local room = width - 2 * naive.transcript.gutter - 2
  local warning
  if counts.errors then
    local suffix = " · " .. plural(counts.errors, "error")
    local remaining = room - naive.str.width(suffix)
    if remaining >= #"Worked" then
      room = remaining
      warning = ui.span(suffix, "warning")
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

---@param turns Naive.TranscriptTurn[]
---@param view {window: integer, width: integer}
---@return Naive.Node[]
local function render_summary(turns, view)
  if #turns == 1 then
    if active[turns[1].status] then return compact(turns[1], view) end
    if turns[1].status ~= "done" then return naive.transcript.views.full(turns[1], view) end
  end

  local timing = { ms = 0 }
  local entries = {}
  for index, turn in ipairs(turns) do
    local reply = last_answer(turn)
    add_time(timing, turn, reply and turn.items[reply].status == "completed" and not turn.error and turn.items[reply])
    local prompt = turn.prompt
    local fold_prompt = clean_turn(turn) and continuation_prompt(prompt) and (#turns > 1 or #turn.items > 0)
    if index == 1 and not fold_prompt then
      entries[#entries + 1] = { item = prompt, split = true }
    else
      entries[#entries + 1] = { item = prompt, update = agent_update(prompt) }
    end
    for _, item in ipairs(turn.items) do
      if item.kind == "prompt" and continuation_prompt(item) then
        entries[#entries + 1] = { item = item, update = agent_update(item) }
      elseif human_steer(item) then
        entries[#entries + 1] = { item = item, split = true }
      else
        entries[#entries + 1] = { item = item, barrier = hard_barrier(item) }
      end
    end
  end

  local blocks, folded = {}, false
  local function emit_segment(first, last)
    if first > last then return end
    local answer
    for i = last, first, -1 do
      if entries[i].item.kind == "message" then
        answer = i
        break
      end
    end
    local replied = answer and entries[answer].item.status == "completed" and not turns[#turns].error
    local children = {}
    local counts = {
      calls = 0, edits = 0, agents = 0,
      ms = not folded and timing.ms or nil,
      estimated = not folded and timing.estimated or nil,
    }
    local function flush()
      if #children == 0 then return end
      local id = children[1].source.id
      local key = folded and ("worked:" .. (id ~= "" and id or tostring(#blocks + 1))) or "worked"
      blocks[#blocks + 1] = ui.fold {
        key = key,
        summary = worked_line(counts, view.width),
        children = children,
      }
      folded = true
      children, counts = {}, { calls = 0, edits = 0, agents = 0 }
    end
    for i = first, last do
      local entry = entries[i]
      local item = entry.item
      local foldable = not entry.barrier
        and i ~= answer
        and (item.status == "completed" or (item.status == "failed" and replied and i < answer))
      if foldable then
        children[#children + 1] = ui.item(item)
        totals(counts, item, entry.update)
      else
        flush()
        blocks[#blocks + 1] = ui.item(item)
      end
    end
    flush()
  end

  local start = 1
  for i, entry in ipairs(entries) do
    if entry.split then
      emit_segment(start, i - 1)
      blocks[#blocks + 1] = ui.item(entry.item)
      start = i + 1
    end
  end
  emit_segment(start, #entries)
  return blocks
end

---@type Naive.TranscriptGroupProjection
local turn_summary = {
  join = join_summary,
  render = render_summary,
}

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
