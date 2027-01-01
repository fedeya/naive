local worker = naive --[[@as Naive.Worker]]
local agents = require("naive.backends.codex.agents")
local compaction = require("naive.backends.turn").compaction
local thinking = require("naive.backends.thinking")
local command = require("naive.backends.codex.command")
local image = require("naive.backends.codex.image")
local mcp = require("naive.backends.codex.mcp")
local edit = require("naive.backends.codex.edit")
---@param turn Naive.CodexTurn
---@param cwd string?
---@param live? table
---@return Naive.HistoricalTurn?
local function decode(turn, cwd, live)
  if not worker.json.is_array(turn.items) then return nil end
  ---@type string?, Naive.ItemSnapshot[]
  local prompt, items = nil, {}
  local known = live or {}
  for index, item in ipairs(turn.items) do
    if item.type == "userMessage" and type(item.content) == "table" then
      local parts = {}
      for _, part in ipairs(item.content) do
        if type(part.text) == "string" then parts[#parts + 1] = part.text end
      end
      local text = table.concat(parts, "\n")
      if not prompt then
        prompt = text
      elseif text ~= "" then
        items[#items + 1] = {
          id = item.id or ("naive:steer:" .. index), kind = "prompt", status = "completed", text = text,
        }
      end
    elseif item.type == "contextCompaction" and type(item.id) == "string" and item.id:find("%S") then
      items[#items + 1] = compaction(item.id)
    elseif item.type == "agentMessage" and type(item.id) == "string" and type(item.text) == "string" then
      items[#items + 1] = { id = item.id, kind = "message", status = live and index == #turn.items and "running" or "completed", text = item.text }
    elseif item.type == "collabAgentToolCall" or item.type == "subAgentActivity" then
      agents(item, function(snapshot) items[#items + 1] = snapshot end, known)
    elseif item.type == "reasoning" then
      local snapshot = thinking.codex(item)
      if snapshot then items[#items + 1] = snapshot end
    elseif item.type == "commandExecution" then
      local snapshot = command(item)
      if snapshot then items[#items + 1] = snapshot end
    elseif item.type == "imageView" then
      local snapshot = image(item, cwd, true, true)
      if snapshot then items[#items + 1] = snapshot end
    elseif item.type == "mcpToolCall" then
      local snapshot = mcp(item)
      if snapshot then items[#items + 1] = snapshot end
    elseif item.type == "fileChange" then
      local snapshot = edit(item)
      if snapshot then items[#items + 1] = snapshot end
    end
  end
  local status = turn.status
  if status ~= "completed" and status ~= "failed" then status = "interrupted" end
  return {
    native_turn_id = type(turn.id) == "string" and turn.id or nil,
    prompt = prompt or "", items = items, status = status,
    duration_ms = math.type(turn.durationMs) == "integer" and turn.durationMs >= 0 and turn.durationMs or nil,
    error = type(turn.error) == "table" and turn.error.message or nil,
  }
end

---@param rpc Naive.Rpc
---@param thread string
---@param done Naive.HistoryDone
---@param before? string
---@param limit integer
---@param cwd string?
local function load(rpc, thread, done, before, limit, cwd)
  ---@type Naive.HistoricalTurn[], table<string, boolean>
  local turns, seen = {}, {}
  ---@param cursor? string
  local function page(cursor)
    rpc:request("thread/turns/list", {
      threadId = thread, sortDirection = "desc", itemsView = "full",
      limit = limit == 0 and 50 or math.min(50, limit - #turns), cursor = cursor or worker.json.null,
    }, function(result, err)
      if err then return done(nil, err.message) end
      if type(result) ~= "table" or not worker.json.is_array(result.data) then
        return done(nil, "Invalid history response")
      end
      for _, turn in ipairs(result.data) do
        local value = decode(turn, cwd)
        if not value then return done(nil, "Missing turn messages") end
        turns[#turns + 1] = value
      end
      local next_cursor = result.nextCursor
      if type(next_cursor) == "string" and (next_cursor == cursor or seen[next_cursor]) then
        return done(nil, "Repeated history cursor")
      end
      if type(next_cursor) ~= "string" or (limit > 0 and #turns >= limit) then
        for i = 1, #turns // 2 do
          local j = #turns - i + 1
          turns[i], turns[j] = turns[j], turns[i]
        end
        return done(turns, nil, type(next_cursor) == "string" and next_cursor or nil)
      end
      seen[next_cursor] = true
      page(next_cursor)
    end)
  end
  page(before)
end

local function normalize(item)
  local kind = item.type
  item.type = kind:sub(1, 1):lower() .. kind:sub(2)
  if kind == "AgentMessage" then
    local parts = {}
    for _, part in ipairs(item.content) do
      if type(part.text) == "string" then parts[#parts + 1] = part.text end
    end
    item.text = table.concat(parts, "\n")
  elseif kind == "Reasoning" then
    item.summary = item.summary_text
    item.raw_content = nil
  elseif kind == "ImageView" then
    item.path = require("naive.link_target")(item.path, true) or item.path
  elseif kind == "CommandExecution" then
    if type(item.command) == "table" then item.command = table.concat(item.command, " ") end
    item.aggregatedOutput, item.exitCode, item.commandActions = item.aggregated_output, item.exit_code, item.parsed_cmd
  elseif kind == "FileChange" then
    local changes = {}
    for path, change in pairs(item.changes) do
      changes[#changes + 1] = { path = path, kind = change, diff = change.unified_diff or change.content }
    end
    item.changes = changes
  end
  if type(item.duration) == "table" then
    item.durationMs = item.duration.secs * 1000 + item.duration.nanos // 1000000
  end
  return item
end

local function rollout(id)
  local path = assert(require("naive.backends.locate").codex(id), "Local Codex rollout not found")
  local file <close> = assert(io.open(path, "rb"))
  local turns, turn, completed = {}, nil, false
  for line in file:lines() do
    local row = worker.json.decode(line)
    local p = type(row) == "table" and row.type == "event_msg" and row.payload
    if p and p.type == "task_started" then
      turn = { items = worker.json.decode("[]"), status = "interrupted" }
      turns[#turns + 1] = turn
    elseif turn and p and p.type == "item_completed" and type(p.item) == "table" then
      completed = true
      turn.items[#turn.items + 1] = normalize(p.item)
    elseif turn and p and p.type == "task_complete" then
      turn.status = "completed"
      turn.durationMs = p.duration_ms
    end
  end
  assert(completed, "No completed Codex items in this rollout")
  return turns
end

local function offline(log, done, cursor, limit, cwd)
  local page = {}
  local stop = tonumber(cursor) or #log
  local first = limit == 0 and 1 or math.max(1, stop - limit + 1)
  for i = first, stop do page[#page + 1] = assert(decode(log[i], cwd)) end
  done(page, nil, first > 1 and tostring(first - 1) or nil)
end

return { load = load, decode = decode, rollout = rollout, offline = offline }
