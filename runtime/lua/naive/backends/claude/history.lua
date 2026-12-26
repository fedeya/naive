-- Read a conversation from the file where Claude Code keeps it. The CLI has no
-- command for this, and its own SDK reads the same file.
local worker = naive --[[@as Naive.Worker]]
local thinking = require("naive.backends.thinking")
local compaction = require("naive.backends.compaction")
local tools = require("naive.backends.claude.tools")

local path_cache = {}
local path_cache_count = 0

---Never use io.popen here. A program that another thread starts meanwhile
---inherits its pipe and keeps the reader waiting until that program exits.
---@param id string
---@param done fun(path?: string)
local function find(id, done)
  -- The ID becomes part of a pattern.
  if not id:match("^[%w-]+$") then return done() end
  local root = os.getenv("CLAUDE_CONFIG_DIR")
  if not root or root == "" then root = (os.getenv("HOME") or "") .. "/.claude" end
  local cache_key = root .. "\0" .. id
  local cached = path_cache[cache_key]
  if cached then
    local stat = worker.fs.stat(cached)
    if stat and stat.type == "file" then return done(cached) end
    path_cache[cache_key] = nil
    path_cache_count = path_cache_count - 1
  end
  ---@type string?
  local path
  -- Its folder depends on the project path, which may have moved.
  worker.spawn({
    "find", "-L", root .. "/projects", "-mindepth", "2", "-maxdepth", "2", "-name", id .. ".jsonl",
  }, {
    on_line = function(line) if not path or line < path then path = line end end,
    on_exit = function()
      if path then
        if path_cache_count >= 256 then
          path_cache = {}
          path_cache_count = 0
        end
        path_cache[cache_key] = path
        path_cache_count = path_cache_count + 1
      end
      done(path)
    end,
  })
end

-- Slash commands are saved with the tags that describe them.
---@param text string
---@return string
local function prompt(text)
  -- Quoted messages can themselves contain slash command tags.
  if text:find("^<naive%-context bytes=%d+>") then return text end
  local name = text:match("<command%-name>(.-)</command%-name>")
  if not name then return text end
  local args = text:match("<command%-args>(.-)</command%-args>") or ""
  return args:find("%S") and name .. " " .. args or name
end

---@param entry Naive.ClaudeMessage
---@return string?
local function user_prompt(entry)
  local content = entry.message.content
  for _, block in ipairs(type(content) == "table" and content or {}) do
    if block.type == "tool_result" then return nil end
  end
  local text = tools.text(content)
  local origin = type(entry.origin) == "table" and entry.origin.kind or "human"
  if origin ~= "human" or entry.promptSource == "system" or not text:find("%S")
      or text:find("^<local%-command") or text:sub(1, 28) == "[Request interrupted by user" then
    return nil
  end
  return prompt(text)
end

-- Scan back in blocks to a real prompt, then replay only this page forwards.
-- Byte offsets stay valid when Claude appends another turn.
---@param file file*
---@param stop integer
---@param limit integer
---@return integer
local function page_start(file, stop, limit)
  if limit == 0 then return 0 end
  local tail_parts, start, seen = {}, 0, {}
  while stop > 0 do
    local offset = math.max(0, stop - 65536)
    assert(file:seek("set", offset))
    local block = assert(file:read(stop - offset))
    local nl = offset == 0 and 1 or block:find("\n", 1, true)
    if nl then
      local chunk
      if #tail_parts > 0 then
        local ordered = { block }
        for i = #tail_parts, 1, -1 do ordered[#ordered + 1] = tail_parts[i] end
        chunk = table.concat(ordered)
        tail_parts = {}
      else
        chunk = block
      end
      local prompts = {}
      for pos, line in chunk:gmatch("()([^\n]+)") do
        if pos >= nl and line:find('"type":"user"', 1, true) and not line:find('"type":"tool_result"', 1, true) then
          local entry = worker.json.decode(line) --[[@as Naive.ClaudeMessage?]]
          if entry and entry.uuid and type(entry.message) == "table" and not entry.isSidechain
              and not entry.isMeta and not entry.isCompactSummary and entry.subtype ~= "local_command"
              and user_prompt(entry) then
            prompts[#prompts + 1] = { id = entry.uuid, pos = offset + pos - 1 }
          end
        end
      end
      for i = #prompts, 1, -1 do
        local p = prompts[i]
        if not seen[p.id] then
          if limit == 0 then return start end
          seen[p.id] = true
          start, limit = p.pos, limit - 1
        end
      end
      if nl > 1 then
        tail_parts[1] = block:sub(1, nl - 1)
      end
    else
      tail_parts[#tail_parts + 1] = block
    end
    stop = offset
  end
  return 0
end

---@param lines fun(): string?
---@return Naive.HistoricalTurn[]
local function decode(lines)
  ---@type Naive.HistoricalTurn[], table<string, true>
  local turns, seen = {}, {}
  ---@type Naive.HistoricalTurn?, table<string, integer>, table<string, integer>
  local turn, positions, counts = nil, {}, {}

  ---@param text string
  local function open(text)
    turn = { prompt = text, items = {}, status = "completed" }
    turns[#turns + 1] = turn
    positions, counts = {}, {}
  end

  -- A plan reads like a message, as it did during the turn.
  ---@param id string
  ---@param source unknown
  local function plan(id, source)
    local text = type(source) == "table" and tools.str(source.plan)
    if not turn or not text or positions[id] then return end
    turn.items[#turn.items + 1] = { id = id, kind = "message", status = "completed", text = text }
    positions[id] = #turn.items
  end

  ---@param entry Naive.ClaudeMessage
  local function assistant(entry)
    if not turn then return end
    local message = entry.message
    for _, block in ipairs(message.content --[[@as Naive.ClaudeBlock[] ]]) do
      if block.type == "thinking" then
        local key = message.id .. ":thinking"
        counts[key] = (counts[key] or 0) + 1
        local item = thinking.claude(key .. ":" .. counts[key], block.thinking)
        if item then turn.items[#turn.items + 1] = item end
      elseif block.type == "text" and tools.str(block.text) then
        if entry.isApiErrorMessage == true then
          turn.status, turn.error = "failed", block.text
        else
          local count = (counts[message.id] or 0) + 1
          counts[message.id] = count
          turn.items[#turn.items + 1] = {
            id = message.id .. ":" .. count, kind = "message", status = "completed", text = block.text,
          }
        end
      elseif block.type == "tool_use" and block.name == "ExitPlanMode" then
        plan(block.id, block.input)
      elseif block.type == "tool_use" then
        turn.items[#turn.items + 1] = tools.start(block.id, block.name, block.input, false)
        positions[block.id] = #turn.items
      end
    end
  end

  -- The answer of a slash command that ran without the model.
  ---@param id string
  ---@param content unknown
  local function answer(id, content)
    if type(content) ~= "string" then return end
    local text = tools.str(content:match("^<local%-command%-stdout>(.-)</local%-command%-stdout>"))
    if turn and text then
      turn.items[#turn.items + 1] = { id = id, kind = "message", status = "completed", text = text }
    end
  end

  ---@param entry Naive.ClaudeMessage
  local function user(entry)
    local content = entry.message.content
    local result = false
    for _, block in ipairs(type(content) == "table" and content or {}) do
      if block.type == "tool_result" then
        result = true
        local position = positions[block.tool_use_id]
        if not position then
          plan(block.tool_use_id, entry.toolUseResult)
        elseif turn and turn.items[position].kind ~= "message" then
          turn.items[position] = tools.finish(turn.items[position], block, entry.toolUseResult)
        end
      end
    end
    if result then return end
    local text = tools.text(content)
    if text:sub(1, 28) == "[Request interrupted by user" then
      if turn then turn.status = "interrupted" end
      return
    end
    local value = user_prompt(entry)
    if value then open(value) end
  end

  for line in lines do
    -- Most lines are bookkeeping. Skip them without decoding.
    if line:find('"type":"user"', 1, true) or line:find('"type":"assistant"', 1, true)
        or line:find('"type":"queued_command"', 1, true)
        or line:find('"subtype":"compact_boundary"', 1, true)
        or line:find('"subtype":"local_command"', 1, true) then
      local entry = worker.json.decode(line) --[[@as Naive.ClaudeMessage?]]
      local id = entry and entry.uuid
      if turn and entry and entry.type == "system" and entry.subtype == "compact_boundary"
          and tools.str(id) and not seen[id] and not entry.isSidechain then
        seen[id] = true
        turn.items[#turn.items + 1] = compaction(id)
      elseif entry and id and entry.subtype == "local_command" then
        answer(id, entry.content)
      elseif entry and id and not seen[id]
          and not (entry.isSidechain == true or entry.isMeta == true or entry.isCompactSummary == true) then
        seen[id] = true
        local attachment = entry.attachment
        if turn and entry.type == "attachment" and attachment and attachment.type == "queued_command"
            and attachment.commandMode == "prompt" and tools.str(attachment.prompt) then
          turn.items[#turn.items + 1] = {
            id = attachment.source_uuid or id, kind = "prompt", status = "completed", text = attachment.prompt,
          }
        elseif entry.type == "assistant" and type(entry.message) == "table"
            and worker.json.is_array(entry.message.content) then
          assistant(entry)
        elseif entry.type == "user" and type(entry.message) == "table" then
          user(entry)
        end
      end
    end
  end
  -- A tool without a result or a turn with only thinking was cut off.
  for _, past in ipairs(turns) do
    local answered = false
    for _, item in ipairs(past.items) do
      if item.kind ~= "thinking" and item.kind ~= "compaction" then answered = true end
      if item.status == "running" and past.status == "completed" then past.status = "interrupted" end
    end
    if not answered and past.status == "completed" then past.status = "interrupted" end
  end
  return turns
end

---@param path? string
---@param cursor? string
---@param limit integer
---@return Naive.HistoricalTurn[]? turns, string? reason, string? cursor
local function read(path, cursor, limit)
  local file <close> = path and io.open(path, "rb")
  if not file then return nil, "Claude Code no longer has this conversation" end
  local size = assert(file:seek("end"))
  local stop = tonumber(cursor) or size
  if stop > size or stop < 0 then return nil, "Conversation changed while reading history" end
  local start = page_start(file, stop, limit)
  assert(file:seek("set", start))
  local pos = start
  local turns = decode(function()
    if pos >= stop then return nil end
    local line = file:read("L")
    if not line then return nil end
    pos = pos + #line
    return line
  end)
  return turns, nil, start > 0 and tostring(start) or nil
end

---@param id string
---@param done Naive.HistoryDone
---@param cursor? string
---@param limit integer
local function load(id, done, cursor, limit)
  find(id, function(path)
    local ok, turns, reason, older = pcall(read, path, cursor, limit)
    if not ok then return done(nil, tostring(turns)) end
    done(turns, reason, older)
  end)
end

return { load = load, read = read }
