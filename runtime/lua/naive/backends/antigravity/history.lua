local worker = naive --[[@as Naive.Worker]]
local compaction = require("naive.backends.compaction")
local diffs = require("naive.backends.diff")
local session = require("naive.backends.session")
local timestamp = require("naive.timestamp")

local opening, closing = "<naive-instructions>\n", "\n</naive-instructions>"
local legacy = "You are running in Naive. Naive tools operate on this session.\n\n"

---@param value unknown
---@return string?
local function str(value)
  return type(value) == "string" and value:find("%S") and value or nil
end

---@param text string
---@return boolean
local function is_instructions(text)
  if text:sub(1, #opening) == opening and text:sub(-#closing) == closing then
    return true
  end
  if text:sub(1, #legacy) ~= legacy then
    return false
  end
  local body = text:sub(#legacy + 1)
  return body:find("After creating or pushing to a GitHub pull request,", 1, true) == 1
    or body:find("Naive skills are folders of instructions", 1, true) == 1
end

---@param text string
---@return string
local function strip_instructions(text)
  local last
  local pos = 1
  while true do
    local found = text:find(opening, pos, true)
    if not found then
      break
    end
    last, pos = found, found + 1
  end
  if last then
    local suffix = text:sub(last):gsub("%s+$", "")
    if is_instructions(suffix) then
      return text:sub(1, last - 1):gsub("%s+$", "")
    end
  end
  local old = text:find(legacy, 1, true)
  if old then
    local suffix = text:sub(old):gsub("%s+$", "")
    if is_instructions(suffix) then
      return text:sub(1, old - 1):gsub("%s+$", "")
    end
  end
  return text
end

---@param content unknown
---@return string?
local function extract_prompt(content)
  if type(content) ~= "string" then
    return nil
  end
  local body = content:match("^<USER_REQUEST>\r?\n(.-)\r?\n</USER_REQUEST>\r?\n<ADDITIONAL_METADATA>")
    or content:match("^<USER_REQUEST>\r?\n(.-)\r?\n</USER_REQUEST>%s*$")
    or content:match("^<USER_REQUEST>(.-)</USER_REQUEST>")
    or content
  body = strip_instructions(body)
  return str(body)
end

---@param text string
---@return string
local function strip_timestamps(text)
  text = text:gsub("^Created At: [^\r\n]*\r?\n", "")
  text = text:gsub("^Completed At: [^\r\n]*\r?\n", "")
  return text
end

---@param path string
---@return string
local function file_label(path)
  return "File " .. diffs.short(path)
end

---@param args table
---@return string?
local function edit_diff(args)
  local path = str(args.Path)
  if not path then
    return nil
  end
  if type(args.Edits) == "table" and #args.Edits > 0 then
    local parts = { path }
    for _, entry in ipairs(args.Edits) do
      if type(entry) == "table" and type(entry.Replacement) == "string" then
        local before = type(entry.Target) == "string" and entry.Target or ""
        parts[#parts + 1] = diffs.change(before, entry.Replacement)
      end
    end
    if #parts > 1 then
      return table.concat(parts, "\n")
    end
    return nil
  end
  if type(args.Replacement) == "string" then
    local before = type(args.Target) == "string" and args.Target or ""
    return path .. "\n" .. diffs.change(before, args.Replacement)
  end
  return nil
end

---@param id string
---@param call table
---@return Naive.ItemSnapshot
local function start_tool(id, call)
  local name = str(call.name) or "tool"
  local args = type(call.args) == "table" and call.args or {}
  if name == "run_command" then
    local cmd = str(args.CommandLine)
    return {
      id = id,
      kind = "command",
      status = "running",
      title = cmd or str(args.toolSummary) or name,
      data = cmd and { command = cmd } or {},
    }
  end
  if name == "edit_file" then
    local path = str(args.Path)
    return {
      id = id,
      kind = "edit",
      status = "running",
      title = path and file_label(path) or name,
      text = edit_diff(args),
    }
  end
  if name == "write_file" then
    local path = str(args.Path)
    local content = type(args.Content) == "string" and args.Content or nil
    return {
      id = id,
      kind = "edit",
      status = "running",
      title = path and file_label(path) or name,
      text = path and content and (path .. "\n" .. diffs.whole(content, "add")) or nil,
    }
  end
  if name == "read_file" then
    local path = str(args.Path)
    return {
      id = id,
      kind = "tool",
      status = "running",
      title = path and file_label(path) or name,
    }
  end
  if name == "call_mcp_tool" then
    local server, tool_name = str(args.ServerName), str(args.ToolName)
    local title = tool_name and ("MCP Tool " .. tool_name) or name
    local data
    if server == "naive" and tool_name then
      local mcp_name = "naive_" .. tool_name
      data = { tool = mcp_name }
      if type(args.Arguments) == "table" and next(args.Arguments) then
        data.input = args.Arguments
      end
    end
    return {
      id = id,
      kind = "tool",
      status = "running",
      title = title,
      data = data,
    }
  end
  return {
    id = id,
    kind = "tool",
    status = "running",
    title = "Run " .. name,
  }
end

---@param item Naive.ItemSnapshot
---@param entry table
local function finish_tool(item, entry)
  local status = entry.status
  if status == "ERROR" or status == "CANCELED" or status == "INVALID" then
    item.status = "failed"
  elseif status == "DONE" or (status == "RUNNING" and str(entry.content)) then
    item.status = "completed"
  end
  local output = type(entry.content) == "string" and strip_timestamps(entry.content) or nil
  if item.kind == "command" then
    item.data = item.data or {}
    if type(entry.exit_code) == "number" then
      item.data.exit_code = entry.exit_code
    end
  end
  if item.kind ~= "edit" or not item.text or item.status == "failed" then
    local text = str(output) or str(entry.error)
    if text then
      item.text = text
    end
  end
  if item.data and str(item.data.tool) then
    session(item, item.data.input)
  end
end

---@param file file*
---@param stop integer
---@param limit integer
---@return integer
local function page_start(file, stop, limit)
  if limit == 0 then
    return 0
  end
  local tail_parts, start = {}, 0
  while stop > 0 do
    local offset = math.max(0, stop - 65536)
    assert(file:seek("set", offset))
    local block = assert(file:read(stop - offset))
    local nl = offset == 0 and 1 or block:find("\n", 1, true)
    if nl then
      local chunk
      if #tail_parts > 0 then
        local ordered = { block }
        for i = #tail_parts, 1, -1 do
          ordered[#ordered + 1] = tail_parts[i]
        end
        chunk = table.concat(ordered)
        tail_parts = {}
      else
        chunk = block
      end
      local prompts = {}
      for pos, line in chunk:gmatch("()([^\n]+)") do
        if pos >= nl and line:find('"USER_INPUT"', 1, true) then
          local ok, entry = pcall(worker.json.decode, line)
          if ok and type(entry) == "table" and entry.type == "USER_INPUT" and extract_prompt(entry.content) then
            prompts[#prompts + 1] = offset + pos - 1
          end
        end
      end
      for i = #prompts, 1, -1 do
        if limit == 0 then
          return start
        end
        start, limit = prompts[i], limit - 1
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

local function created(entry)
  local ok, seconds = pcall(timestamp, entry.created_at)
  if ok and seconds then return math.tointeger(seconds) end
end

local function reply_data(text, cwd, started, at)
  if not started or not at or at < started then return end
  local data = {}
  if worker.message_data then
    local ok, meta = pcall(worker.message_data, text, cwd, true)
    if ok and type(meta) == "table" then data = meta end
  end
  data.turn_elapsed_ms = (at - started) * 1000
  return data
end

---@param lines fun(): string?
---@param cwd? string
---@return Naive.HistoricalTurn[]
local function decode(lines, cwd)
  ---@type Naive.HistoricalTurn[]
  local turns = {}
  ---@type Naive.HistoricalTurn?
  local turn
  local started
  local pending, pending_head = {}, 1

  for line in lines do
    if line:find("%S") then
      local ok, entry = pcall(worker.json.decode, line)
      if ok and type(entry) == "table" then
        local kind = entry.type
        if kind == "USER_INPUT" then
          local text = extract_prompt(entry.content)
          if text then
            started = created(entry)
            turn = { prompt = text, items = {}, status = "completed" }
            turns[#turns + 1] = turn
            pending, pending_head = {}, 1
          end
        elseif turn and kind == "CHECKPOINT" then
          local id = "checkpoint-" .. tostring(entry.step_index or #turn.items)
          turn.items[#turn.items + 1] = compaction(id)
        elseif turn and kind == "PLANNER_RESPONSE" then
          local step_id = tostring(entry.step_index or #turn.items)
          if str(entry.thinking) then
            turn.items[#turn.items + 1] = {
              id = "thinking-" .. step_id,
              kind = "thinking",
              title = "Thought",
              status = "completed",
              text = entry.thinking,
            }
          end
          if str(entry.content) then
            turn.items[#turn.items + 1] = {
              id = "message-" .. step_id,
              kind = "message",
              status = "completed",
              text = entry.content,
              data = reply_data(entry.content, cwd, started, created(entry)),
            }
          end
          if type(entry.tool_calls) == "table" then
            pending, pending_head = {}, 1
            for index, call in ipairs(entry.tool_calls) do
              if type(call) == "table" then
                local item = start_tool("tool-" .. step_id .. "-" .. index, call)
                turn.items[#turn.items + 1] = item
                pending[#pending + 1] = item
              end
            end
          end
        elseif turn and kind == "GENERIC" then
          local queued = pending[pending_head]
          if queued then
            pending[pending_head] = nil
            pending_head = pending_head + 1
            finish_tool(queued, entry)
          end
        end
      end
    end
  end

  for _, past in ipairs(turns) do
    local answered = false
    for _, item in ipairs(past.items) do
      if item.kind ~= "thinking" and item.kind ~= "compaction" then
        answered = true
      end
      if item.status == "running" and past.status == "completed" then
        past.status = "interrupted"
      end
    end
    if not answered and past.status == "completed" then
      past.status = "interrupted"
    end
  end
  return turns
end

---@param id string
---@return string?
local function find(id)
  if type(id) ~= "string" or not id:match("^[%w-]+$") then
    return nil
  end
  local root = os.getenv("AGY_APP_DATA_DIR")
  if not root or root == "" then
    root = (os.getenv("HOME") or "") .. "/.gemini/antigravity-cli"
  end
  local dir = root .. "/brain/" .. id .. "/.system_generated/logs/"
  for _, name in ipairs { "transcript_full.jsonl", "transcript.jsonl" } do
    local path = dir .. name
    local stat = worker.fs.stat(path)
    if stat and stat.type == "file" then
      return path
    end
  end
  return nil
end

---@param path? string
---@param cursor? string
---@param limit integer
---@param cwd? string
---@return Naive.HistoricalTurn[]? turns, string? reason, string? cursor
local function read(path, cursor, limit, cwd)
  local file <close> = path and io.open(path, "rb")
  if not file then
    return nil, "Antigravity transcript is not available locally"
  end
  local size = assert(file:seek("end"))
  local stop = tonumber(cursor) or size
  if stop > size or stop < 0 then
    return nil, "Conversation changed while reading history"
  end
  local start = page_start(file, stop, limit)
  assert(file:seek("set", start))
  local pos = start
  local turns = decode(function()
    if pos >= stop then
      return nil
    end
    local line = file:read("L")
    if not line then
      return nil
    end
    pos = pos + #line
    return line
  end, cwd)
  return turns, nil, start > 0 and tostring(start) or nil
end

---@param id string
---@param done Naive.HistoryDone
---@param cursor? string
---@param limit integer
---@param cwd string
---@param fallback fun()
local function load(id, done, cursor, limit, cwd, fallback)
  local path = find(id)
  if not path then
    if not cursor and fallback then
      return fallback()
    end
    return done(nil, "Antigravity no longer has this conversation")
  end
  local ok, turns, reason, older = pcall(read, path, cursor, limit, cwd)
  if not ok or not turns or (not cursor and #turns == 0 and fallback) then
    if not cursor and fallback then
      return fallback()
    end
    return done(nil, ok and reason or tostring(turns))
  end
  done(turns, reason, older)
end

return {
  load = load,
  read = read,
  is_instructions = is_instructions,
  extract_prompt = extract_prompt,
}
