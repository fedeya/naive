local worker = naive --[[@as Naive.Worker]]
local agents = require("naive.backends.codex.agents")
local compaction = require("naive.backends.compaction")
local thinking = require("naive.backends.thinking")
local command = require("naive.backends.codex.command")
local image = require("naive.backends.codex.image")
local mcp = require("naive.backends.codex.mcp")
local edit = require("naive.backends.codex.edit")
local function message(item)
  local parts = {}
  for _, part in ipairs(item.content) do
    if type(part.text) == "string" then parts[#parts + 1] = part.text end
  end
  return table.concat(parts, "\n")
end

local function active_prompt(turn)
  if not worker.json.is_array(turn.items) then return nil end
  for _, item in ipairs(turn.items) do
    if item.type == "userMessage" and type(item.content) == "table" then return message(item) end
  end
  return ""
end

---@param turn Naive.CodexTurn
---@param cwd string?
---@param live? table
---@param thumbnail? Naive.MakeThumbnail
---@return Naive.HistoricalTurn?
local function decode(turn, cwd, live, thumbnail)
  if not worker.json.is_array(turn.items) then return nil end
  ---@type string?, Naive.ItemSnapshot[]
  local prompt, items = nil, {}
  local known = live or {}
  for index, item in ipairs(turn.items) do
    if item.type == "userMessage" and type(item.content) == "table" then
      local text = message(item)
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
      local snapshot = image(item, cwd, true, not live, thumbnail)
      if snapshot then items[#items + 1] = snapshot end
    elseif item.type == "mcpToolCall" then
      local snapshot = mcp(item, thumbnail)
      if snapshot then items[#items + 1] = snapshot end
    elseif item.type == "fileChange" then
      local snapshot = edit(item)
      if snapshot then items[#items + 1] = snapshot end
    end
  end
  local status = turn.status
  if status ~= "completed" and status ~= "failed" then status = "interrupted" end
  return {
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
---@param thumbnail Naive.MakeThumbnail
local function load(rpc, thread, done, before, limit, cwd, thumbnail)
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
        local value = decode(turn, cwd, nil, thumbnail)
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

return { load = load, decode = decode, active_prompt = active_prompt }
