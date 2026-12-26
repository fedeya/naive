-- Transcript items for the tools of Claude Code.
local worker = naive --[[@as Naive.Worker]]
local diffs = require("naive.backends.diff")
local images = require("naive.backends.images")
local session = require("naive.backends.session")
local M = {}

M.declined = "The user declined this action."
-- Claude Code uses this text when an interruption or another client declines.
local rejected = "The user doesn't want to proceed with this tool use"
-- Previews read the file to show line numbers. Skip very large ones.
local LIMIT = 1 << 20

---@param value unknown
---@return string?
local function str(value)
  return type(value) == "string" and value:find("%S") and value or nil
end
M.str = str

---@param path string
---@return string
local function name(path)
  return path:match("([^/]+)/?$") or path
end

---@param path string
---@return string?
local function read(path)
  local file = io.open(path, "rb")
  if not file then return nil end
  local size = file:seek("end")
  local text = size and size <= LIMIT and file:seek("set") and file:read("a") or nil
  file:close()
  return text
end

---@param text string
---@param old string
---@param new string
---@param all boolean
---@return string?
local function replace(text, old, new, all)
  if old == "" then return text == "" and new or nil end
  ---@type string[], integer
  local parts, from = {}, 1
  while true do
    local first, last = text:find(old, from, true)
    if not first or not last then break end
    parts[#parts + 1] = text:sub(from, first - 1)
    parts[#parts + 1] = new
    from = last + 1
    if not all then break end
  end
  if #parts == 0 then return nil end
  parts[#parts + 1] = text:sub(from)
  return table.concat(parts)
end

---@param hunks Naive.ClaudeHunk[]
---@return string
local function join(hunks)
  ---@type string[]
  local lines = {}
  for _, hunk in ipairs(hunks) do
    lines[#lines + 1] = ("@@ -%d,%d +%d,%d @@"):format(
      hunk.oldStart, hunk.oldLines, hunk.newStart, hunk.newLines)
    for _, line in ipairs(hunk.lines) do lines[#lines + 1] = line end
  end
  return table.concat(lines, "\n")
end

-- What an edit is about to do. The file has not changed yet.
---@param tool string
---@param input table
---@param live boolean
---@return string diff
---@return boolean created
local function preview(tool, input, live)
  local before = live and read(input.file_path) or nil
  if tool == "Write" then
    local content = type(input.content) == "string" and input.content or ""
    if before then return diffs.change(before, content), false end
    return diffs.whole(content, "add"), live
  end
  local old = type(input.old_string) == "string" and input.old_string or ""
  local new = type(input.new_string) == "string" and input.new_string or ""
  local after = before and replace(before, old, new, input.replace_all == true)
  if before and after then return diffs.change(before, after), false end
  return diffs.change(old, new), false
end

---@param id string
---@param path string
---@param diff string
---@param created boolean
---@param status Naive.ItemStatus
---@return Naive.ItemSnapshot
local function edit(id, path, diff, created, status)
  local added, removed = diffs.count(diff)
  local verb = created and "Create  " or "Edit    "
  return {
    id = id, kind = "edit", status = status,
    title = ("%s%s  +%d -%d"):format(verb, diffs.short(path), added, removed),
    text = path .. "\n" .. diff,
    data = { files = { {
      path = path, kind = created and "add" or "update", added = added, removed = removed,
    } } },
  }
end

---@type table<string, fun(input: table): string?>
local titles = {
  Read = function(i) return str(i.file_path) and "Read    " .. name(i.file_path) end,
  Glob = function(i) return str(i.pattern) and "List    " .. i.pattern end,
  Grep = function(i)
    if not str(i.pattern) then return nil end
    return "Search  " .. i.pattern .. (str(i.path) and " in " .. name(i.path) or "")
  end,
  WebFetch = function(i) return str(i.url) and "Fetch   " .. i.url end,
  WebSearch = function(i) return str(i.query) and "Search  " .. i.query end,
  Agent = function(i) return str(i.description) and "Agent   " .. i.description end,
  Skill = function(i) return str(i.skill) and "Skill   " .. i.skill end,
  NotebookEdit = function(i) return str(i.notebook_path) and "Edit    " .. diffs.short(i.notebook_path) end,
  AskUserQuestion = function(i)
    local first = type(i.questions) == "table" and i.questions[1]
    return type(first) == "table" and str(first.question) and "Ask     " .. first.question or nil
  end,
}
titles.Task = titles.Agent

---@param tool string
---@param input table
---@return string
local function title(tool, input)
  local describe = titles[tool]
  local server, method = tool:match("^mcp__(.-)__(.+)$")
  return describe and describe(input) or server and server .. " · " .. method or tool
end

---The item for a tool that Claude is about to run.
---@param id string
---@param tool string
---@param input table
---@param live boolean False for a saved conversation, whose files have moved on.
---@return Naive.ItemSnapshot
function M.start(id, tool, input, live)
  if tool == "Bash" and str(input.command) then
    return {
      id = id, kind = "command", status = "running", title = "Shell   " .. input.command,
      data = { command = input.command },
    }
  elseif (tool == "Edit" or tool == "Write") and str(input.file_path) then
    local diff, created = preview(tool, input, live)
    return edit(id, input.file_path, diff, created, "running")
  end
  return {
    id = id, kind = "tool", status = "running", title = title(tool, input),
    data = { tool = tool, input = input,
      agent = (tool == "Agent" or tool == "Task") and { title = str(input.description) or tool } or nil },
  }
end

---@param content unknown
---@param data? table
---@return string
function M.text(content, data)
  if type(content) == "string" then return content end
  if not worker.json.is_array(content) then return "" end
  ---@type string[]
  local parts = {}
  local add = images.tool()
  for index, block in ipairs(content --[[@as Naive.ClaudeBlock[] ]]) do
    if type(block) == "table" and block.type == "text" and type(block.text) == "string" then
      parts[#parts + 1] = block.text
    elseif type(block) == "table" and block.type == "image" then
      local source = block.source
      if data and type(source) == "table" and source.type == "base64" then
        add(data, index, source.data)
      end
      parts[#parts + 1] = "[Image]"
    end
  end
  return table.concat(parts, "\n")
end

---The same item once Claude has its result.
---@param item Naive.ItemSnapshot
---@param block Naive.ClaudeBlock
---@param detail unknown Structured output, whose shape depends on the tool.
---@return Naive.ItemSnapshot
function M.finish(item, block, detail)
  local text = M.text(block.content, not block.is_error and item.data or nil)
  if block.is_error == true then
    if text == M.declined or text:sub(1, #rejected) == rejected then
      return { id = item.id, kind = item.kind, status = "declined", title = item.title, data = item.data }
    end
    local data = item.data or {}
    data.exit_code = math.tointeger(tonumber(text:match("^Exit code (%d+)")))
    return {
      id = item.id, kind = item.kind, status = "failed", title = item.title, text = text, data = data,
    }
  end
  if item.kind == "edit" then
    if type(detail) == "table" and type(detail.filePath) == "string" then
      local created = detail.type == "create"
      local hunks = detail.structuredPatch
      if created and type(detail.content) == "string" then
        return edit(item.id, detail.filePath, diffs.whole(detail.content, "add"), true, "completed")
      elseif worker.json.is_array(hunks) and #hunks > 0 then
        return edit(item.id, detail.filePath, join(hunks), false, "completed")
      end
    end
    return { id = item.id, kind = "edit", status = "completed", title = item.title, data = item.data }
  end
  local done = {
    id = item.id, kind = item.kind, status = "completed", title = item.title, text = text, data = item.data,
  }
  local data = item.data or {}
  return str(data.tool) and data.tool:find("^mcp__naive__") and session(done, data.input) or done
end

return M
