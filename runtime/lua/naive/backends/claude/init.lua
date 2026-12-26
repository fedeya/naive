---@class Naive.ClaudeBlock
---@field source? {type: string, data?: string}
---@field type string
---@field id string
---@field name string
---@field input table
---@field text? string
---@field thinking? string
---@field tool_use_id string
---@field content? unknown
---@field is_error? boolean

---@class Naive.ClaudeHunk
---@field oldStart integer
---@field oldLines integer
---@field newStart integer
---@field newLines integer
---@field lines string[]

---@class Naive.ClaudeMessage
---@field suggestion? string
---@field type string
---@field subtype? string
---@field content? unknown
---@field uuid? string
---@field session_id? string
---@field message {id: string, content: string|Naive.ClaudeBlock[]}
---@field parent_tool_use_id? string
---@field attachment? {type: string, prompt: unknown, source_uuid?: string, commandMode?: string}
---@field isReplay? boolean
---@field isMeta? boolean
---@field isSidechain? boolean
---@field isCompactSummary? boolean
---@field isApiErrorMessage? boolean
---@field origin? {kind: string}
---@field promptSource? string
---@field tool_use_result? unknown
---@field toolUseResult? unknown The same value in a saved conversation.
---@field event? table
---@field error? string
---@field is_error? boolean
---@field result? string
---@field errors? string[]
---@field terminal_reason? string
---@field user_message_uuid? string
---@field command_uuid? string
---@field state? string
---@field tasks? {task_id?: string}[]
---@field permissionMode? string
---@field status? string
---@field request_id? string
---@field request? Naive.ClaudeRequest
---@field response? {request_id: string, response?: table, error?: string}

---@class Naive.ClaudeRequest
---@field subtype string
---@field tool_name string
---@field tool_use_id? string
---@field input table
---@field decision_reason? string
---@field permission_suggestions? table[]
---@field suppress_always_allow_rule? boolean

---@class Naive.ClaudePending
---@field id string The control request to answer.
---@field decide fun(action: string, text?: string): table?

---@class Naive.ClaudeTurn
---@field run Naive.Run
---@field text string
---@field uuid string Identifies the prompt in everything that Claude Code reports.
---@field sent boolean
---@field steering? {uuid: string, done: fun(error?: string), previous?: Naive.ClaudeMessage}
---@field begun boolean
---@field activity? string
---@field interrupted boolean
---@field spoke boolean
---@field message? string The message that is arriving.
---@field streaming? string The text or thinking block that is arriving.
---@field thoughts table<string, Naive.Thought>
---@field counts table<string, {streamed: integer, final: integer}> Text and thinking blocks counted separately per message.
---@field items table<string, Naive.ItemSnapshot> Tools without a result.
---@field requests table<string, Naive.ClaudePending>
---@field moves table<string, true> Calls that enter or leave a worktree.

---@class Naive.ClaudeConversation
---@field suggest? boolean Expect one suggestion after a successful result.
---@field integration? Naive.AgentIntegration
---@field connected? table<string, Naive.McpServer>
---@field id? string
---@field cwd string Where Naive last asked it to work.
---@field located? string Where Claude went by itself. It returns there when resumed.
---@field process? Naive.WorkerProcess
---@field launch? Naive.ClaudeLaunch
---@field mode? string
---@field turn? Naive.ClaudeTurn
---@field fresh? boolean Whether the process has not reported its settings yet.
---@field failure? string
---@field run? Naive.Run The latest one, which also reports work that outlives it.
---@field tasks table[] Commands and agents still running in the background.
---@field earlier table<string, true> Tasks from before the latest prompt, such as a development server.
---@field woken boolean Claude is answering a finished task without a prompt.
---@field background integer What the latest run reported.
---@field used integer
---@field tokens? integer Tokens that the last message left in the conversation.
---@field window? integer Tokens that fit in the model of this process.
---@field controls table<string, fun(reply: table?, err: string?)>

local worker = naive --[[@as Naive.Worker]]
local activity = require("naive.backends.activity")
local compaction = require("naive.backends.compaction")
local servers = require("naive.backends.servers")
local ordered = servers.ordered
local private = require("naive.backends.private")
local survey = require("naive.backends.questions")
local thinking = require("naive.backends.thinking")
local history = require("naive.backends.claude.history")
local options = require("naive.backends.claude.options")
local tools = require("naive.backends.claude.tools")
local str = tools.str

-- Each conversation has a process, which stays ready for the next prompt.
local IDLE_LIMIT = 4

---@type Naive.Backend
local backend

---@return string
local function uuid()
  return (("xxxxxxxx-xxxx-4xxx-8xxx-xxxxxxxxxxxx"):gsub("x", function()
    return ("%x"):format(math.random(0, 15))
  end))
end

---@param request Naive.ClaudeRequest
---@return table[]?
local function session_rules(request)
  if request.suppress_always_allow_rule == true or not worker.json.is_array(request.permission_suggestions) then
    return nil
  end
  -- A rule for this command comes with a change of mode that allows much more.
  -- Only use the latter when nothing narrower is on offer.
  ---@type table[], table[]
  local rules, modes = {}, {}
  for _, suggestion in ipairs(request.permission_suggestions) do
    suggestion.destination = "session"
    local list = suggestion.type == "setMode" and modes or rules
    list[#list + 1] = suggestion
  end
  if #rules > 0 then return rules end
  return #modes > 0 and modes or nil
end

---@param flags table<string, boolean>
---@return Naive.Handlers
local function connect(_, flags)
  ---@type table<integer, Naive.ClaudeConversation>, integer
  local conversations, clock = {}, 0
  local program = assert(backend.program)
  local api = {}

  ---@param conversation Naive.ClaudeConversation
  ---@param request table
  ---@param callback? fun(reply: table?, err: string?)
  local function control(conversation, request, callback)
    local id = uuid()
    conversation.controls[id] = callback
    conversation.process:send({ type = "control_request", request_id = id, request = request })
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param id string
  ---@param response table
  local function reply(conversation, id, response)
    conversation.process:send({
      type = "control_response",
      response = { subtype = "success", request_id = id, response = response },
    })
  end

  -- Old conversations resume from disk, so their idle processes can go.
  local function retire()
    ---@type Naive.ClaudeConversation[]
    local idle = {}
    for _, conversation in pairs(conversations) do
      if conversation.process and not conversation.turn and #conversation.tasks == 0
          and not conversation.woken then
        idle[#idle + 1] = conversation
      end
    end
    table.sort(idle, function(a, b) return a.used > b.used end)
    for i = IDLE_LIMIT + 1, #idle do
      idle[i].process:close()
      idle[i].process = nil
    end
  end

  -- A finished task wakes Claude, so the work goes on until that answer ends.
  ---@param conversation Naive.ClaudeConversation
  local function background(conversation)
    local count = conversation.woken and 1 or 0
    for _, task in ipairs(conversation.tasks) do
      if not conversation.earlier[task.task_id or ""] then count = count + 1 end
    end
    if count == conversation.background then return end
    conversation.background = count
    conversation.run:background(count)
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param status Naive.Outcome
  ---@param reason? string
  local function finish(conversation, status, reason)
    local turn = conversation.turn
    if not turn then return end
    conversation.turn = nil
    if status == "completed" then
      -- A streamed block may have no corresponding assistant snapshot.
      for id, thought in pairs(turn.thoughts) do
        local item = thinking.claude(id, nil, thought)
        if item then turn.run:item(item) end
      end
    end
    conversation.suggest = conversation.suggest and status == "completed"
    turn.run:finish(status, reason and private.hide(reason))
    retire()
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param tokens? integer
  local function context(conversation, tokens)
    conversation.tokens = tokens or conversation.tokens
    if conversation.tokens and conversation.window then
      conversation.run:context(conversation.tokens, conversation.window)
    end
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param message Naive.ClaudeMessage
  local function begin(conversation, message)
    local turn = conversation.turn
    if not turn or turn.begun then return end
    local id = str(message.session_id)
    if not id or (conversation.id and conversation.id ~= id) then
      conversation.process:kill()
      return finish(conversation, "failed", "Claude Code opened a different conversation")
    end
    conversation.id, turn.begun = id, true
    turn.run:started(id)
    if conversation.window then return end
    -- Messages count tokens but never name the window of the model.
    local process = conversation.process
    control(conversation, { subtype = "get_context_usage" }, function(usage)
      local window = type(usage) == "table" and usage.maxTokens
      if conversation.process ~= process or type(window) ~= "number" or window <= 0 then return end
      conversation.window = window
      context(conversation)
    end)
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param id string
  ---@param text string
  local function user_message(conversation, id, text)
    conversation.process:send({
      type = "user", uuid = id, parent_tool_use_id = worker.json.null,
      message = { role = "user", content = text },
    })
  end

  ---@param conversation Naive.ClaudeConversation
  local function send(conversation)
    local turn = conversation.turn
    if not turn then return end
    if turn.interrupted then return finish(conversation, "interrupted") end
    turn.sent = true
    user_message(conversation, turn.uuid, turn.text)
  end

  ---@param turn Naive.ClaudeTurn
  ---@param id string
  ---@param kind "streamed"|"final"
  ---@return string
  local function block_id(turn, id, kind)
    local count = turn.counts[id] or { streamed = 0, final = 0 }
    turn.counts[id] = count
    count[kind] = count[kind] + 1
    return id .. ":" .. count[kind]
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param event table
  local function stream(conversation, event)
    local turn = assert(conversation.turn)
    if event.type == "message_delta" then
      local usage = type(event.usage) == "table" and event.usage or {}
      -- The totals of a message that consulted another model repeat its context.
      for _, step in ipairs(worker.json.is_array(usage.iterations) and usage.iterations or {}) do
        if step.type == "message" then usage = step end
      end
      local function count(key) return type(usage[key]) == "number" and usage[key] or 0 end
      local input = count("input_tokens") + count("cache_creation_input_tokens") + count("cache_read_input_tokens")
      -- Without input this is a placeholder.
      if input > 0 then context(conversation, input + count("output_tokens")) end
    elseif event.type == "message_start" then
      turn.message = event.message.id
    elseif event.type == "content_block_start" then
      local block = event.content_block
      turn.streaming = nil
      if block.type == "text" then
        turn.streaming = block_id(turn, turn.message, "streamed")
      elseif block.type == "thinking" then
        local id = block_id(turn, turn.message .. ":thinking", "streamed")
        turn.streaming = id
        turn.thoughts[id] = thinking.start()
        if str(block.thinking) then thinking.delta(turn.run, id, turn.thoughts[id], block.thinking) end
      end
    elseif event.type == "content_block_delta" and turn.streaming then
      local id, delta = turn.streaming, event.delta
      if turn.thoughts[id] and delta.type == "thinking_delta" then
        thinking.delta(turn.run, id, turn.thoughts[id], delta.thinking)
      elseif not turn.thoughts[id] and delta.type == "text_delta" then
        turn.spoke = true
        turn.run:delta(id, delta.text)
      end
    elseif event.type == "content_block_stop" then
      local thought = turn.streaming and turn.thoughts[turn.streaming]
      if thought then thought.stopped = os.time() end
      turn.streaming = nil
    end
  end

  ---@param turn Naive.ClaudeTurn
  ---@param message Naive.ClaudeMessage
  local function assistant(turn, message)
    -- The result of the turn repeats this error.
    if str(message.error) then return end
    for _, block in ipairs(message.message.content --[[@as Naive.ClaudeBlock[] ]]) do
      if block.type == "thinking" then
        local id = block_id(turn, message.message.id .. ":thinking", "final")
        local item = thinking.claude(id, block.thinking, turn.thoughts[id])
        turn.thoughts[id] = nil
        if item then turn.run:item(item) end
      elseif block.type == "text" then
        local id = block_id(turn, message.message.id, "final")
        if str(block.text) then
          turn.spoke = true
          turn.run:final(id, block.text)
        end
      -- The request to leave plan mode shows the plan.
      elseif block.type == "tool_use" and block.name ~= "ExitPlanMode" then
        local item = tools.start(block.id, block.name, block.input, true)
        turn.items[block.id] = item
        if block.name == "EnterWorktree" or block.name == "ExitWorktree" then turn.moves[block.id] = true end
        turn.run:item(item)
      end
    end
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param cwd? string
  local function locate(conversation, cwd)
    if not cwd or cwd == (conversation.located or conversation.cwd) then return end
    conversation.located = cwd
    conversation.run:directory(cwd)
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param turn Naive.ClaudeTurn
  ---@param message Naive.ClaudeMessage
  local function results(conversation, turn, message)
    local content = message.message.content
    for _, block in ipairs(type(content) == "table" and content or {}) do
      local item = block.type == "tool_result" and turn.items[block.tool_use_id]
      if item then
        turn.items[block.tool_use_id] = nil
        local detail = message.tool_use_result
        if turn.moves[block.tool_use_id] and type(detail) == "table" then
          -- Leaving a worktree also names the one it left.
          locate(conversation, str(detail.restoredCwd) or str(detail.originalCwd) or str(detail.worktreePath))
        end
        local done = tools.finish(item, block, message.tool_use_result)
        if done.status == "declined" and turn.interrupted then done.status = "interrupted" end
        turn.run:item(done)
      end
    end
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param message Naive.ClaudeMessage
  local function result(conversation, message)
    local turn = conversation.turn
    local errors = worker.json.is_array(message.errors) and message.errors or {}
    local reason = str(message.result) or str(errors[1]) or "Turn failed"
    if not turn or not turn.begun then
      -- A failure to start arrives before the prompt is accepted.
      if message.is_error then conversation.failure = reason end
      conversation.woken = false
      return background(conversation)
    end
    local prompt = str(message.user_message_uuid)
    if prompt and prompt ~= turn.uuid then return end
    -- Claude may finish the original answer before starting the queued input.
    -- Keep routing the continuation to the same run until it has its own result.
    if turn.steering and not turn.interrupted then
      turn.steering.previous = message
      return
    end
    if turn.interrupted or (str(message.terminal_reason) or ""):sub(1, 7) == "aborted" then
      finish(conversation, "interrupted")
    elseif message.is_error then
      finish(conversation, "failed", reason)
    else
      -- Some slash commands only answer here.
      if not turn.spoke and str(message.result) then turn.run:final("result:" .. turn.uuid, message.result) end
      finish(conversation, "completed")
    end
  end

  ---@param turn Naive.ClaudeTurn
  ---@param key string
  ---@param pending Naive.ClaudePending
  ---@param spec Naive.RequestSpec
  local function offer(turn, key, pending, spec)
    turn.requests[key] = pending
    spec.id = key
    turn.run:request(spec)
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param id string
  ---@param input table
  local function questions(conversation, id, input)
    local turn = assert(conversation.turn)
    local spec = survey.build(input.questions, "question", id)
    if not spec then
      return reply(conversation, id, { behavior = "deny", message = "Unsupported question format." })
    end
    offer(turn, id, { id = id, decide = function(action, text)
      local answers = survey.answers(input.questions, "question", action, text)
      if not answers then return { behavior = "deny", message = "The user cancelled the questions." } end
      input.answers = answers
      return { behavior = "allow", updatedInput = input }
    end }, spec)
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param id string
  ---@param request Naive.ClaudeRequest
  local function plan(conversation, id, request)
    local turn = assert(conversation.turn)
    if str(request.input.plan) then
      turn.spoke = true
      turn.run:final(request.tool_use_id or id, request.input.plan)
    end
    local modes = { approve = "default", approve_session = "acceptEdits" }
    offer(turn, id, { id = id, decide = function(action)
      if not modes[action] then
        return { behavior = "deny", message = "The user wants to keep planning." }
      end
      -- The next prompt sets the session's own mode again.
      conversation.mode = nil
      return { behavior = "allow", updatedInput = request.input, updatedPermissions = {
        { type = "setMode", mode = modes[action], destination = "session" },
      } }
    end }, {
      id = id, kind = "approval", title = "Approve this plan", actions = {
        { id = "approve", label = "Approve" },
        { id = "approve_session", label = "Approve and accept edits" },
        { id = "decline", label = "Keep planning" },
      },
    })
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param id string
  ---@param request Naive.ClaudeRequest
  local function approval(conversation, id, request)
    local turn = assert(conversation.turn)
    local item = turn.items[request.tool_use_id]
      or tools.start(id, request.tool_name, request.input, true)
    local command = item.kind == "command" and item.data and item.data.command
    local description = str(command) or (item.title or request.tool_name):gsub("%s+", " ")
    if str(request.decision_reason) then description = description .. " · " .. request.decision_reason end
    local rules = session_rules(request)
    local actions = { { id = "approve", label = "Approve" } }
    if rules then actions[2] = { id = "approve_session", label = "Approve for this session" } end
    actions[#actions + 1] = { id = "decline", label = "Decline" }
    offer(turn, id, { id = id, decide = function(action)
      if action == "decline" then return { behavior = "deny", message = tools.declined } end
      return {
        behavior = "allow", updatedInput = request.input,
        updatedPermissions = action == "approve_session" and rules or nil,
      }
    end }, {
      id = id, kind = "approval", title = "Approval", description = description, actions = actions,
      data = turn.items[request.tool_use_id] and { item = item.id } or nil,
    })
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param id string
  ---@param request Naive.ClaudeRequest
  local function ask(conversation, id, request)
    local turn = conversation.turn
    if request.subtype == "elicitation" then
      if turn then turn.run:notice("Naive cannot show this MCP form yet · declined") end
      return reply(conversation, id, { action = "decline" })
    elseif request.subtype ~= "can_use_tool" then
      return conversation.process:send({ type = "control_response", response = {
        subtype = "error", request_id = id, error = "Request unsupported by Naive",
      } })
    elseif not turn or not turn.begun or turn.interrupted then
      -- Work in the background has no turn where the user could answer.
      return reply(conversation, id, {
        behavior = "deny", message = "The user can only approve this during a turn. Ask again then.",
      })
    end
    if request.tool_name == "AskUserQuestion" and worker.json.is_array(request.input.questions)
        and #request.input.questions > 0 then
      questions(conversation, id, request.input)
    elseif request.tool_name == "ExitPlanMode" then
      plan(conversation, id, request)
    else
      approval(conversation, id, request)
    end
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param message Naive.ClaudeMessage
  local function receive(conversation, message)
    local turn = conversation.turn
    local kind = message.type
    if kind == "control_response" and message.response then
      local callback = conversation.controls[message.response.request_id]
      conversation.controls[message.response.request_id] = nil
      if callback then callback(message.response.response, str(message.response.error)) end
      return
    elseif kind == "control_request" and message.request then
      return ask(conversation, message.request_id, message.request)
    elseif kind == "control_cancel_request" then
      if not turn then return end
      for key, pending in pairs(turn.requests) do
        if pending.id == message.request_id then
          turn.requests[key] = nil
          turn.run:resolved(key)
        end
      end
      return
    elseif kind == "prompt_suggestion" then
      if not turn and conversation.suggest and message.session_id == conversation.id and str(message.suggestion) then
        conversation.suggest = false
        conversation.run:signal { kind = "prompt_suggestion", text = message.suggestion }
      end
      return
    elseif kind == "result" then
      return result(conversation, message)
    elseif kind == "system" and message.subtype == "background_tasks_changed" then
      conversation.tasks = message.tasks
      return background(conversation)
    elseif not turn and kind == "system"
        and (message.subtype == "task_notification" or message.subtype == "init") then
      -- The notification precedes the empty task list and the answer.
      conversation.suggest = false
      conversation.woken = true
      return background(conversation)
    end
    if not turn then return end
    local pending = turn.steering
    if pending and ((kind == "command_lifecycle" and message.command_uuid == pending.uuid)
        or (kind == "user" and message.isReplay == true and message.uuid == pending.uuid)) then
      if message.session_id ~= conversation.id then return end
      if message.state == "cancelled" then
        turn.steering = nil
        pending.done("Claude Code cancelled the queued message")
        if pending.previous then result(conversation, pending.previous) end
      elseif kind == "user" or message.state == "started" then
        turn.steering = nil
        -- Input absorbed after a tool call still belongs to the original UUID.
        if pending.previous then turn.uuid, turn.spoke = pending.uuid, false end
        pending.done()
      end
      return
    end
    if kind == "command_lifecycle" and message.command_uuid == turn.uuid then
      if message.state == "started" then
        begin(conversation, message)
      elseif message.state == "cancelled" then
        finish(conversation, "interrupted")
      end
    elseif kind == "user" and message.isReplay == true then
      -- Older versions do not report the life of a command.
      if message.uuid == turn.uuid then begin(conversation, message) end
    elseif not turn.begun or str(message.parent_tool_use_id) then
      -- Another turn, or a subagent that has its own item.
      return
    elseif kind == "stream_event" then
      if message.event.type ~= "ping" then activity(turn, nil) end
      stream(conversation, message.event)
    elseif kind == "assistant" then
      activity(turn, nil)
      assistant(turn, message)
    elseif kind == "user" then
      results(conversation, turn, message)
    elseif kind == "system" and message.subtype == "init" and conversation.fresh then
      -- An organization can forbid a mode. Approvals change it later on purpose.
      conversation.fresh = false
      -- Later in the process, this follows every cd in a shell command.
      locate(conversation, str(message.cwd))
      if options.mode(message.permissionMode) ~= conversation.mode then
        turn.run:notice("Claude Code is using other permissions · " .. tostring(message.permissionMode))
      end
    elseif kind == "system" and message.subtype == "api_retry" then
      activity(turn, "retrying")
    elseif kind == "system" and message.subtype == "status" then
      if message.status == "compacting" then
        activity(turn, "compacting")
      elseif turn.activity == "compacting" then
        activity(turn, nil)
      end
    elseif kind == "system" and message.subtype == "compact_boundary" then
      activity(turn, nil)
      turn.run:item(compaction(str(message.uuid) or uuid()))
      local tokens = type(message.compact_metadata) == "table" and message.compact_metadata.post_tokens
      if type(tokens) == "number" then context(conversation, tokens) end
    end
  end

  -- Claude Code expands ${NAME} in this configuration. Private values travel
  -- in the environment of the child instead of its command line.
  ---@param integration? Naive.AgentIntegration
  ---@return table<string, table>? servers, table<string, string>? env
  local function mcp_servers(integration)
    if not integration then return nil end
    local servers, env, count = {}, {}, 0
    ---@param values? table<string, string>
    local function references(values)
      local names
      for key, value in ordered(values) do
        count = count + 1
        local name = "NAIVE_MCP_VALUE_" .. count
        names = names or {}
        env[name], names[key] = value, "${" .. name .. "}"
      end
      return names
    end
    for name, spec in ordered(integration.servers) do
      if spec.url then
        servers[name] = { type = "http", url = spec.url, headers = references(spec.headers) }
      else
        servers[name] = { command = spec.command, args = spec.args, env = references(spec.env) }
      end
    end
    local server = integration.server
    if server then
      for key, value in pairs(server.env) do env[key] = value end
      servers.naive = { command = server.command, args = server.args, env = {
        NAIVE_MCP_SOCKET = "${NAIVE_MCP_SOCKET}", NAIVE_MCP_TOKEN = "${NAIVE_MCP_TOKEN}",
      } }
    end
    if next(servers) then return servers, env end
  end

  ---@param conversation Naive.ClaudeConversation
  ---@param launch Naive.ClaudeLaunch
  local function start(conversation, launch)
    local command = {
      program, "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
      "--include-partial-messages", "--replay-user-messages", "--permission-prompt-tool", "stdio",
    }
    local integration = conversation.integration
    conversation.connected = integration and integration.servers
    servers.connecting(conversation.run, conversation.connected)
    local servers, env = mcp_servers(integration)
    if servers then
      table.insert(command, "--mcp-config")
      table.insert(command, worker.json.encode({ mcpServers = servers }))
    end
    if integration and integration.instructions then
      table.insert(command, "--append-system-prompt")
      table.insert(command, integration.instructions)
    end
    table.move(launch.args, 1, #launch.args, #command + 1, command)
    if conversation.id then table.move({ "--resume", conversation.id }, 1, 2, #command + 1, command) end
    conversation.launch, conversation.mode, conversation.fresh = launch, launch.mode, true
    conversation.controls, conversation.tasks, conversation.failure = {}, {}, nil
    conversation.window = nil
    ---@type Naive.WorkerProcess
    local process
    process = worker.spawn(command, {
      cwd = conversation.cwd, env = env,
      on_message = function(message)
        if conversation.process == process then receive(conversation, message) end
      end,
      on_exit = function(exit)
        if conversation.process ~= process then return end
        conversation.process = nil
        conversation.tasks, conversation.woken = {}, false
        background(conversation)
        if conversation.launch ~= launch then
          -- It only stopped to apply other options.
          start(conversation, conversation.launch)
          return send(conversation)
        end
        local reason = conversation.failure or exit.error or str(exit.stderr)
        finish(conversation, "failed", (reason or "Claude Code stopped"):gsub("%s+$", ""))
      end,
    })
    conversation.process = process
  end

  ---@param publish fun(options: Naive.OptionSpec[])
  function api.options(publish)
    options.describe(program, publish)
  end

  ---@param id string
  ---@param done Naive.HistoryDone
  ---@param cursor? string
  ---@param limit integer
  ---@param integration? Naive.AgentIntegration
  function api.history(id, done, cursor, limit, _, _, integration)
    private.learn(integration)
    history(id, done, cursor, limit)
  end

  ---@param run Naive.Run
  ---@param text string
  ---@param done fun(error?: string)
  function api.steer(run, text, done)
    local conversation = conversations[run.session]
    local turn = conversation and conversation.turn
    if not turn or turn.run ~= run or not turn.begun or turn.interrupted or turn.steering then
      return done("Claude Code cannot accept input right now")
    end
    local id = uuid()
    turn.steering = { uuid = id, done = done }
    user_message(conversation, id, text)
  end

  ---@param run Naive.Run
  function api.interrupt(run)
    local conversation = conversations[run.session]
    local turn = conversation and conversation.turn
    if not turn or turn.run ~= run then return end
    turn.interrupted = true
    if not turn.sent then return finish(conversation, "interrupted") end
    control(conversation, { subtype = "interrupt", cancel_queued = true })
  end

  ---@param run Naive.Run
  ---@param key string
  ---@param action string
  ---@param text? string
  function api.respond(run, key, action, text)
    local conversation = conversations[run.session]
    local turn = conversation and conversation.turn
    if not turn or turn.run ~= run then return end
    local pending = turn.requests[key]
    if not pending then return end
    turn.requests[key] = nil
    local decision = pending.decide(action, text)
    if decision then reply(conversation, pending.id, decision) end
    run:resolved(key)
  end

  ---@param run Naive.Run
  ---@param text string
  ---@param cwd string
  ---@param native_id? string
  ---@param chosen? table<string, string>
  ---@param integration? Naive.AgentIntegration
  function api.submit(run, text, cwd, native_id, chosen, integration)
    chosen = chosen or {}
    local problem = options.problem(chosen)
    if problem then return run:finish("failed", problem) end
    local conversation = conversations[run.session]
    if not conversation or conversation.id ~= native_id then
      if conversation and conversation.process then conversation.process:kill() end
      conversation = { id = native_id, cwd = cwd, tasks = {}, used = 0, controls = {} }
      conversations[run.session] = conversation
    end
    -- Any later process must start with the latest integration.
    conversation.integration = integration
    private.learn(integration)
    local moved = cwd ~= conversation.cwd and cwd ~= conversation.located
    if moved then conversation.located = nil end
    conversation.cwd = cwd
    clock = clock + 1
    conversation.used = clock
    conversation.run, conversation.background, conversation.woken = run, 0, false
    conversation.earlier = {}
    for _, task in ipairs(conversation.tasks) do
      if task.task_id then conversation.earlier[task.task_id] = true end
    end
    conversation.turn = {
      run = run, text = text, uuid = uuid(), sent = false, begun = false, interrupted = false, spoke = false,
      counts = {}, items = {}, requests = {}, thoughts = {}, moves = {},
    }
    local suggest = run.from_draft and flags.prompt_suggestions == true
    -- Changing this CLI flag restarts Claude. Keep its background commands alive.
    if conversation.process and #conversation.tasks > 0 then suggest = conversation.launch.suggest end
    conversation.suggest = run.from_draft and suggest
    local launch = options.launch(chosen, suggest)
    local current = integration and integration.servers
    local revised, restart = servers.changes(conversation.connected, current)
    local function reconnect(index)
      local name = revised[index]
      if not name then
        if #revised > 0 then conversation.connected = current end
        return send(conversation)
      end
      run:signal { kind = "mcp_connect", name = name }
      control(conversation, { subtype = "mcp_reconnect", serverName = name }, function(_, err)
        if not conversation.turn or conversation.turn.run ~= run then return end
        local reason = err and err:lower() or ""
        -- A failed server leaves Claude and its other tools usable. Resume
        -- only for a CLI that does not implement the control itself.
        if reason:match("^unknown control") or reason:match("^unsupported control")
            or reason:match("^unknown request subtype") or reason:match("^unsupported request subtype") then
          conversation.launch = launch
          return conversation.process:kill()
        end
        reconnect(index + 1)
      end)
    end
    if not conversation.process then
      start(conversation, launch)
      send(conversation)
    elseif restart or moved or conversation.launch.key ~= launch.key then
      -- A process cannot change its directory. Another one resumes there.
      conversation.launch = launch
      conversation.process:kill()
    elseif conversation.mode ~= launch.mode then
      -- An interrupt can end this turn before Claude confirms the change.
      -- The next prompt must then confirm its own permissions.
      conversation.mode = nil
      control(conversation, { subtype = "set_permission_mode", mode = launch.mode }, function(_, err)
        if not conversation.turn or conversation.turn.run ~= run then return end
        -- Never run a prompt with other permissions than requested.
        if err then return finish(conversation, "failed", err) end
        conversation.mode = launch.mode
        reconnect(1)
      end)
    else
      reconnect(1)
    end
  end

  return api
end

backend = {
  connect = connect,
  program = "claude",
  capabilities = { history = true, interrupt = true, steer = true, respond = true },
}

return backend
