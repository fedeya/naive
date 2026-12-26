-- Local preview reader. Only the selected thread IDs come from the workspace.
-- Never start a provider, resume a thread or execute a recorded command.
local worker = naive --[[@as Naive.Worker]]
local json = worker.json

local function locate(dir, depth, suffix)
  for _, entry in ipairs(worker.fs.list(dir) or {}) do
    if depth == 0 and entry.type == "file" and (entry.name == suffix or entry.name:sub(-#suffix - 1) == "-" .. suffix) then
      return dir .. "/" .. entry.name
    elseif depth > 0 and entry.type == "directory" then
      local path = locate(dir .. "/" .. entry.name, depth - 1, suffix)
      if path then return path end
    end
  end
end

-- Rollout item_completed records use the internal names for the public
-- thread items. Reuse the same Codex decoder for folds, tools and media.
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

local function codex(path)
  local file <close> = assert(io.open(path, "rb"))
  local turns, turn, completed = {}, nil, false
  for line in file:lines() do
    local row = json.decode(line)
    local p = type(row) == "table" and row.type == "event_msg" and row.payload
    if p and p.type == "task_started" then
      turn = { items = json.decode("[]"), status = "interrupted" }
      turns[#turns + 1] = turn
    elseif turn and p and p.type == "item_completed" and type(p.item) == "table" then
      completed = true
      turn.items[#turn.items + 1] = normalize(p.item)
    elseif turn and p and p.type == "task_complete" then
      turn.status = "completed"
    end
  end
  assert(completed, "No completed Codex items in this rollout")
  return turns
end

local function home(variable, suffix)
  local value = os.getenv(variable)
  return value and value ~= "" and value or assert(os.getenv("HOME")) .. suffix
end

return {
  capabilities = { history = true },
  connect = function()
    local files, logs = {}, {}
    -- Materialize video posters in the reader. The UI still has no processes.
    local images = require("naive.backends.images")
    worker.message_data = function(text, cwd) return images.message(text, cwd, false) end
    return {
      submit = function() error("Local session previews cannot submit") end,
      history = function(id, done, cursor, limit, cwd)
        local provider = worker.threads[id]
        if not provider then return done(nil, "Only the selected session has history") end
        assert(id:match("^[%w-]+$"), "Invalid thread ID")
        if provider == "claude" then
          local root = home("CLAUDE_CONFIG_DIR", "/.claude")
          files[id] = files[id] or locate(root .. "/projects", 1, id .. ".jsonl")
          assert(files[id], "Local Claude Code transcript not found")
          return done(require("naive.backends.claude.history").read(files[id], cursor, limit))
        end
        assert(provider == "codex", "No offline reader for " .. provider)
        if not logs[id] then
          local root = home("CODEX_HOME", "/.codex")
          local path = locate(root .. "/sessions", 3, id .. ".jsonl")
            or locate(root .. "/archived_sessions", 0, id .. ".jsonl")
          logs[id] = codex(assert(path, "Local Codex rollout not found"))
        end
        local log, page = logs[id], {}
        local stop = tonumber(cursor) or #log
        local first = limit == 0 and 1 or math.max(1, stop - limit + 1)
        local decode = require("naive.backends.codex.history").decode
        for i = first, stop do page[#page + 1] = assert(decode(log[i], cwd)) end
        done(page, nil, first > 1 and tostring(first - 1) or nil)
      end,
    }
  end,
}
