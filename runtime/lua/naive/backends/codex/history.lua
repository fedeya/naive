local worker = naive --[[@as Naive.Worker]]
local thinking = require("naive.backends.thinking")
local command = require("naive.backends.codex.command")
local edit = require("naive.backends.codex.edit")
-- Reading saved messages must not acquire a live writer on a restored thread.
---@param turn Naive.CodexTurn
---@return Naive.HistoricalTurn?
local function decode(turn)
  if not worker.json.is_array(turn.items) then return nil end
  ---@type string?, Naive.ItemSnapshot[]
  local prompt, items = nil, {}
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
    elseif item.type == "agentMessage" and type(item.id) == "string" and type(item.text) == "string" then
      items[#items + 1] = { id = item.id, kind = "message", status = "completed", text = item.text }
    elseif item.type == "reasoning" then
      local snapshot = thinking.codex(item)
      if snapshot then items[#items + 1] = snapshot end
    elseif item.type == "commandExecution" then
      local snapshot = command(item)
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
    error = type(turn.error) == "table" and turn.error.message or nil,
  }
end

---@param rpc Naive.Rpc
---@param thread string
---@param done Naive.HistoryDone
return function(rpc, thread, done)
  ---@type Naive.HistoricalTurn[], table<string, boolean>
  local turns, seen = {}, {}
  ---@param cursor? string
  local function page(cursor)
    rpc:request("thread/turns/list", {
      threadId = thread, sortDirection = "asc", itemsView = "full",
      limit = 50, cursor = cursor or worker.json.null,
    }, function(result, err)
      if err then return done(nil, err.message) end
      if type(result) ~= "table" or not worker.json.is_array(result.data) then
        return done(nil, "Invalid history response")
      end
      for _, turn in ipairs(result.data) do
        local value = decode(turn)
        if not value then return done(nil, "Missing turn messages") end
        turns[#turns + 1] = value
      end
      local next_cursor = result.nextCursor
      if type(next_cursor) ~= "string" then return done(turns) end
      if seen[next_cursor] then return done(nil, "Repeated history cursor") end
      seen[next_cursor] = true
      page(next_cursor)
    end)
  end
  page()
end
