local M = {}

---@param file file*
---@param stop integer
---@param limit integer
---@param match_line fun(line: string): string|boolean|nil
---@return integer
function M.page_start(file, stop, limit, match_line)
  if limit == 0 then
    return 0
  end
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
        if pos >= nl then
          local key = match_line(line)
          if key then
            prompts[#prompts + 1] = { key = key, pos = offset + pos - 1 }
          end
        end
      end
      for i = #prompts, 1, -1 do
        local entry = prompts[i]
        if entry.key == true or not seen[entry.key] then
          if limit == 0 then
            return start
          end
          if entry.key ~= true then
            seen[entry.key] = true
          end
          start, limit = entry.pos, limit - 1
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

---@param turns Naive.HistoricalTurn[]
function M.finalize_turns(turns)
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
end

---@param path? string
---@param cursor? string
---@param limit integer
---@param missing string
---@param match_line fun(line: string): string|boolean|nil
---@param decode fun(lines: fun(): string?): Naive.HistoricalTurn[]
---@return Naive.HistoricalTurn[]? turns, string? reason, string? cursor
function M.read_page(path, cursor, limit, missing, match_line, decode)
  local file <close> = path and io.open(path, "rb")
  if not file then
    return nil, missing
  end
  local size = assert(file:seek("end"))
  local stop = tonumber(cursor) or size
  if stop > size or stop < 0 then
    return nil, "Conversation changed while reading history"
  end
  local start = M.page_start(file, stop, limit, match_line)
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
  end)
  return turns, nil, start > 0 and tostring(start) or nil
end

return M
