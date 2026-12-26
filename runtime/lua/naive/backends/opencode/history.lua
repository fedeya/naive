-- OpenCode v2 exposes the session API through the CLI. Let it select the
-- local database and handle authentication without opening a listening port.
local worker = naive --[[@as Naive.Worker]]
local transcript = require("naive.backends.acp.transcript")
local json = worker.json

local function encode(value)
  return (value:gsub("[^%w_.~-]", function(c) return ("%%%02X"):format(c:byte()) end))
end

local function tool(part)
  local state = part.state
  local input, metadata = state.input or {}, state.metadata or {}
  local content = {}
  for index, block in ipairs(state.content or {}) do
    -- Match inline ACP images without fetching URIs. Keep a slot for
    -- unsupported files so later images retain their original block index.
    if type(block) == "table" and block.type == "file" and type(block.uri) == "string" then
      local data = block.uri:match("^data:image/[^,]+;base64,(.*)$")
      if data then block = { type = "image", data = data } end
    end
    content[index] = { type = "content", content = block }
  end
  if type(state.error) == "table" then
    content[#content + 1] = { type = "content", content = { type = "text", text = state.error.message } }
  end
  if part.name == "edit" and state.status == "completed" and type(input.filePath) == "string"
      and type(input.oldString) == "string" and type(input.newString) == "string" then
    content = { { type = "diff", path = input.filePath, oldText = input.oldString, newText = input.newString } }
  end
  return {
    sessionUpdate = "tool_call", toolCallId = part.id, title = metadata.title or input.description
      or input.command or input.filePath or part.name,
    kind = part.name == "bash" and "execute" or nil,
    status = state.status == "error" and "failed" or state.status,
    rawInput = input, rawOutput = { metadata = metadata }, content = content,
  }
end

-- Feed the same transcript builder as ACP to retain block IDs and folding.
local function decode(messages)
  local state = { turns = {}, program = "opencode" }
  for i = #messages, 1, -1 do
    local message = messages[i]
    if message.type == "user" then
      assert(type(message.text) == "string")
      transcript.update(state, {
        sessionUpdate = "user_message_chunk", messageId = message.id,
        content = { type = "text", text = message.text },
      })
    elseif message.type == "assistant" then
      for _, part in ipairs(message.content) do
        if part.type == "text" or part.type == "reasoning" then
          transcript.update(state, {
            sessionUpdate = part.type == "text" and "agent_message_chunk" or "agent_thought_chunk",
            messageId = message.id, content = { type = "text", text = part.text },
          })
        elseif part.type == "tool" then
          transcript.update(state, tool(part))
        end
      end
    elseif message.type == "shell" and state.turn then
      local output = message.output and message.output.output or ""
      transcript.update(state, {
        sessionUpdate = "tool_call", toolCallId = message.id, kind = "execute",
        title = message.command, rawInput = { command = message.command },
        rawOutput = { metadata = { exit = message.exit } },
        status = message.status == "exited" and message.exit == 0 and "completed" or "failed",
        content = { { type = "content", content = { type = "text", text = output } } },
      })
    elseif message.type == "idle" and state.turn then
      transcript.flush(state)
      local outcomes = { succeeded = "completed", failed = "failed", interrupted = "interrupted" }
      state.turn.status = assert(outcomes[message.outcome])
      state.turn.error = type(message.error) == "table" and message.error.message or nil
    end
  end
  transcript.flush(state)
  return state.turns
end

return function(id, done, before, limit, cwd, fallback)
  local boundary = before and json.decode(before) or {}
  local skip = boundary.after
  local messages, seen, prompts = {}, {}, 0
  -- A typical turn contains a prompt, an assistant message and an idle event.
  -- Increase the batch for longer turns with multiple tool calls.
  local size = limit == 0 and 64 or math.min(32, 3 * limit)

  local function finish(older)
    if skip then return done(nil, "OpenCode history changed while paging") end
    local ok, turns = pcall(decode, messages)
    if not ok then return done(nil, "Invalid OpenCode message history") end
    done(turns, nil, older and json.encode(older))
  end

  local function page(cursor)
    if cursor then seen[cursor] = true end
    local query = cursor and "cursor=" .. encode(cursor) or "order=desc"
    local path = "/api/session/" .. encode(id) .. "/message?" .. query .. "&limit=" .. size
    local response
    worker.spawn({ "opencode", "api", "GET", path, "--standalone" }, {
      cwd = cwd,
      on_message = function(value) response = value end,
      on_exit = function(exit)
        if exit.code ~= 0 or not response or not json.is_array(response.data)
            or type(response.cursor) ~= "table" then
          -- Older CLIs only support ACP. Never prepend a full replay to a
          -- partial history if a later page fails.
          if not before and not cursor then return fallback() end
          return done(nil, exit.error or "Could not read OpenCode history")
        end
        local next_cursor = response.cursor.next
        if type(next_cursor) ~= "string" then next_cursor = nil end
        if seen[next_cursor] then return done(nil, "Repeated OpenCode history cursor") end
        for index, message in ipairs(response.data) do
          if type(message) ~= "table" or type(message.id) ~= "string" then
            return done(nil, "Invalid OpenCode history response")
          end
          if skip then
            if message.id == skip then skip = nil end
          else
            messages[#messages + 1] = message
            if message.type == "user" then
              prompts = prompts + 1
              if prompts == limit then
                -- Cursors point past whole pages. When a prompt falls inside a
                -- page, reread that page up to its stable ID on the next scroll.
                if index < #response.data then return finish({ cursor = cursor, after = message.id }) end
                return finish(next_cursor and { cursor = next_cursor })
              end
            end
          end
        end
        if not next_cursor or #response.data == 0 then return finish() end
        size = math.min(64, size * 2)
        page(next_cursor)
      end,
    }):close()
  end
  page(boundary.cursor)
end
