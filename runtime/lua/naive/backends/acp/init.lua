local dispatcher = require("naive.rpc")
local worker = naive --[[@as Naive.Worker]]
local transcript = require("naive.backends.acp.transcript")
local empty = worker.json.decode("[]")
local suggestion_prompt = "Predict what the user would type next in their language and style. "
  .. "Return only their message in fewer than 20 words, or nothing if there is no clear next step. "
  .. "Ignore automated messages. Do not use tools."

local ordered = require("naive.backends.servers")
local private = require("naive.backends.private")

local function problem(name, err)
  local reason = type(err.data) == "table" and type(err.data.message) == "string" and err.data.message
  return private.hide(reason or err.message or name .. " request failed")
end

---@param values? table<string, string>
local function named(values)
  local list = worker.json.decode("[]")
  for name, value in ordered(values) do
    table.insert(list, { name = name, value = value })
  end
  return list
end

---@param integration? Naive.AgentIntegration
local function servers(integration, shared)
  if not integration then return empty end
  local list = worker.json.decode("[]")
  local server = integration.server
  if server then
    table.insert(list, { name = "naive", command = server.command, args = server.args, env = named(server.env) })
  end
  for name, spec in ordered(shared) do
    if spec.url then
      table.insert(list, { type = "http", name = name, url = spec.url, headers = named(spec.headers) })
    else
      table.insert(list, { name = name, command = spec.command, args = spec.args or empty, env = named(spec.env) })
    end
  end
  return list
end

local function options(config, keys, agent)
  local specs = {}
  for _, option in ipairs(config) do
    local id = keys[option.id]
    if id and option.type == "select" then
      local choices = { { id = "current", label = "Current " .. option.name:lower() } }
      for _, entry in ipairs(option.options) do
        for _, value in ipairs(entry.options or { entry }) do
          table.insert(choices, { id = value.value, label = value.name, detail = value.description })
        end
      end
      table.insert(specs, { id = id, name = option.name, default = "current", choices = choices })
    end
  end
  specs[#specs + 1] = {
    id = "permissions", name = "Permissions", default = "default", strict = true,
    choices = {
      { id = "default", label = "Agent rules", detail = "Show approval requests from " .. agent.name },
      { id = "full", label = "Full access", detail = agent.full_detail },
    },
  }
  return specs
end

local function lowest_reasoning(config, key)
  if type(config) ~= "table" or type(key) ~= "string" then return nil end
  for _, option in ipairs(config) do
    if option.id == key and option.type == "select" and type(option.options) == "table" then
      local available = {}
      for _, entry in ipairs(option.options) do
        for _, value in ipairs(entry.options or { entry }) do
          if type(value.value) == "string" then available[value.value] = true end
        end
      end
      local target = available.none and "none" or (available.low and "low" or nil)
      if target and option.currentValue ~= target then return target end
      return nil
    end
  end
  return nil
end

local function clean_fork(state, cleanup)
  local fork_id = state.fork_cleanup
  if not fork_id then return end
  state.fork_cleanup = nil
  if cleanup then cleanup(fork_id) end
end

local function close(state, cleanup)
  if not state.closed then
    state.closed = true
    state.process:close()
  end
  clean_fork(state, cleanup)
end

local function maybe_close(state, cleanup)
  if state.closed or not state.finished or state.suggesting then return end
  local remaining = state.title_deadline and state.title_deadline - os.time()
  if not remaining or remaining <= 0 then close(state, cleanup) end
end

local function suggest_title(state, title, cleanup)
  if not state.title_deadline or os.time() > state.title_deadline then return end
  if type(title) ~= "string" or not title:find("%S") then return end
  if not state.started then
    state.early_title = title
    return
  end
  state.run:title(title)
  if not state.run.wants_title then
    state.title_deadline = nil
    maybe_close(state, cleanup)
  end
end

local function accepted(state, confirm_delivery, cleanup)
  if state.delivery and confirm_delivery ~= false then
    local done = state.delivery
    state.delivery, state.delivery_seq = nil, nil
    done()
  end
  if state.sent and not state.started then
    state.started = true
    state.run:started(state.id)
    if state.early_title then suggest_title(state, state.early_title, cleanup) end
  end
end

local function cancel_request(rpc, id)
  rpc:reply(id, { outcome = { outcome = "cancelled" } })
end

local function permission(state, params, id, name, cleanup)
  if not state.sent or state.cancelled or state.id ~= params.sessionId then
    return cancel_request(state.rpc, id)
  end
  accepted(state, state.inflight == 1, cleanup)
  local request = "permission-" .. id
  local actions, values = {}, {}
  local shortcuts = { allow_once = "approve", reject_once = "decline" }
  for _, option in ipairs(params.options) do
    if state.allow_once and option.kind == "allow_once" and type(option.optionId) == "string" then
      return state.rpc:reply(id, { outcome = { outcome = "selected", optionId = option.optionId } })
    end
    local action = shortcuts[option.kind] or ("choice-" .. option.optionId)
    if values[action] then action = "choice-" .. option.optionId end
    values[action] = option.optionId
    table.insert(actions, { id = action, label = option.name })
  end
  if #actions == 0 then return cancel_request(state.rpc, id) end
  state.requests[request] = { id = id, values = values }
  local tool = params.toolCall
  state.run:request({
    id = request, kind = "approval", title = type(tool.title) == "string" and tool.title:find("%S") and tool.title or name .. " permission",
    description = type(tool.rawInput) == "table" and worker.json.encode(tool.rawInput) or nil,
    actions = actions,
    data = type(tool.toolCallId) == "string" and { item = "tool-" .. tool.toolCallId } or nil,
  })
end

local function connect(agent, flags)
  flags = flags or {}
  local name = agent.name
  local cleanup = agent.cleanup
  local keys = { mode = "mode", model = "model", [agent.reasoning] = "reasoning" }
  local order = { "mode", "model", agent.reasoning }
  local api, runs = {}, {}
  local publish, described

  function api.options(callback)
    publish = callback
    agent.discover(function(config)
      if not described then publish(options(config, keys, agent)) end
    end)
  end

  local function configure(state, config)
    state.settings = {}
    for _, option in ipairs(config or {}) do state.settings[option.id] = option.currentValue end
    if publish and config then
      described = true
      publish(options(config, keys, agent))
    end
  end

  local function start(state, cwd, native_id, integration, ready, fail)
    state.program = agent.program
    local rpc, receive = dispatcher(function(message) state.process:send(message) end)
    rpc.jsonrpc, state.rpc = "2.0", rpc
    local argv = { agent.program, "acp" }
    if state.full and agent.full_flag then argv[#argv + 1] = agent.full_flag end
    state.process = worker.spawn(argv, {
      cwd = cwd,
      on_message = function(message)
        if not state.closed then receive(message) end
      end,
      on_exit = function(exit)
        clean_fork(state, cleanup)
        if not state.closed and not state.finished then fail(exit.error or name .. " closed the connection") end
      end,
    })

    rpc:on("session/request_permission", function(params, id) permission(state, params, id, name, cleanup) end)
    rpc:on("session/update", function(params)
      if state.fork_id and params.sessionId == state.fork_id then
        local update = params.update
        local event = update.sessionUpdate
        if event == "agent_message_chunk" then
          local block = update.content
          if type(block) == "table" and block.type == "text" and type(block.text) == "string" then
            state.suggestion_parts[#state.suggestion_parts + 1] = block.text
          end
        elseif event == "tool_call" and not state.fork_aborted then
          state.fork_aborted = true
          state.rpc:notify("session/cancel", { sessionId = state.fork_id })
        end
        return
      end
      if params.sessionId ~= state.id then return end
      local update = params.update
      local event = update.sessionUpdate
      if event == "session_info_update" then
        suggest_title(state, update.title, cleanup)
      elseif event == "usage_update" then
        local used, limit = update.used, update.size
        if state.run and type(used) == "number" and type(limit) == "number" and limit > 0 then
          state.run:context(used, limit)
        end
      elseif state.finished then
        return
      elseif event == "config_option_update" then
        configure(state, update.configOptions)
      elseif state.turns or state.sent then
        if event == "agent_message_chunk" or event == "agent_thought_chunk" or event == "tool_call" then
          accepted(state, state.inflight == 1, cleanup)
        end
        transcript.update(state, update)
      end
    end)

    rpc:request("initialize", {
      protocolVersion = 1, clientCapabilities = {}, clientInfo = { name = "naive", version = worker.version },
    }, function(result, err)
      if err then return fail(problem(name, err)) end
      if result.protocolVersion ~= 1 then return fail(name .. " requires ACP version 1") end
      local meta = result._meta or {}
      state.can_steer = meta.steering and meta.steering.supported
      local capabilities = result.agentCapabilities.sessionCapabilities or {}
      state.can_fork = capabilities.fork ~= nil
      state.can_close = capabilities.close ~= nil
      local method = "session/new"
      if native_id then
        if not state.turns then state.run:progress("resuming") end
        method = not state.turns and capabilities.resume and "session/resume" or "session/load"
      end
      local function open(directory, retried)
        rpc:request(method, {
          cwd = directory, sessionId = native_id, mcpServers = servers(integration, state.servers),
        }, function(response, failure)
          if failure then
            local moved = agent.locate and native_id and type(failure.data) == "table" and failure.data.directory
            if not retried and type(moved) == "string" and moved ~= directory then return open(moved, true) end
            return fail(problem(name, failure))
          end
          local id = response.sessionId or native_id
          if type(id) ~= "string" or id == "" or (native_id and native_id ~= id) then
            return fail(name .. " returned an invalid session ID")
          end
          state.id, state.directory = id, directory
          if retried and state.run then state.run:directory(directory) end
          configure(state, response.configOptions)
          ready()
        end)
      end
      open(cwd)
    end)
  end

  local function start_suggestion(state)
    state.suggesting = true
    state.suggestion_parts = {}
    local function done(text)
      if not state.suggesting then return end
      state.suggesting = false
      if type(text) == "string" and text:find("%S") then
        state.run:signal { kind = "prompt_suggestion", text = text }
      end
      local fork_id = state.fork_id
      state.fork_id = nil
      if fork_id and state.can_close and not state.closed then
        state.rpc:request("session/close", { sessionId = fork_id }, function()
          maybe_close(state, cleanup)
          clean_fork(state, cleanup)
        end)
      else
        maybe_close(state, cleanup)
        clean_fork(state, cleanup)
      end
    end
    state.rpc:request("session/fork", {
      cwd = state.directory, sessionId = state.id, mcpServers = empty,
    }, function(response, err)
      if err or state.closed or type(response) ~= "table" or type(response.sessionId) ~= "string" then
        return done()
      end
      local fork_id = response.sessionId
      state.fork_id, state.fork_cleanup = fork_id, fork_id
      local function ask()
        state.rpc:request("session/prompt", {
          sessionId = fork_id, prompt = { { type = "text", text = suggestion_prompt } },
        }, function(result, failure)
          if failure or state.fork_aborted or type(result) ~= "table" or result.stopReason ~= "end_turn" then
            return done()
          end
          done(table.concat(state.suggestion_parts))
        end)
      end
      local level = lowest_reasoning(response.configOptions, agent.reasoning)
      if level then
        state.rpc:request("session/set_config_option", {
          sessionId = fork_id, configId = agent.reasoning, value = level,
        }, function()
          if not state.closed then ask() end
        end)
      else
        ask()
      end
    end)
  end

  function api.respond(run, request, action)
    local state = runs[run]
    local pending = state and state.requests[request]
    if not pending then return end
    state.requests[request] = nil
    state.rpc:reply(pending.id, { outcome = { outcome = "selected", optionId = pending.values[action] } })
    run:resolved(request)
  end

  local function replay(id, done, cwd)
    local state = { id = id, turns = {}, is_instructions = agent.is_instructions }
    start(state, cwd, id, nil, function()
      close(state, cleanup)
      transcript.flush(state)
      done(state.turns)
    end, function(reason)
      close(state, cleanup)
      done(nil, reason)
    end)
  end

  function api.history(id, done, cursor, limit, cwd)
    if not cwd then return done(nil, name .. " requires a UTF-8 project path") end
    if not agent.history then return replay(id, done, cwd) end
    agent.history(id, done, cursor, limit, cwd, function() replay(id, done, cwd) end)
  end

  function api.steer(run, text, done)
    local state = runs[run]
    if not state or not state.started or state.cancelled or state.pending or state.delivery then
      return done(name .. " cannot accept input right now")
    end
    if agent.steering == "prompt" then
      transcript.flush(state)
      state.prompt(text, done, false)
      return
    end
    local pending = { text = text, done = done, waiting = state.can_steer }
    state.pending = pending
    if not state.can_steer then return end
    state.rpc:request("_session/steering", {
      sessionId = state.id, prompt = { { type = "text", text = text } },
    }, function(result, err)
      if state.cancelled then return end
      pending.waiting = false
      if err or result.outcome ~= "promptRequired" then
        state.pending = nil
        if err then
          done(problem(name, err))
        elseif result.outcome == "injected" then
          transcript.flush(state)
          done()
        else
          done(name .. " did not confirm delivery")
        end
      end
      if state.ended then state.ended() end
    end)
  end

  function api.interrupt(run)
    local state = runs[run]
    if not state or state.cancelled then return end
    state.cancelled = true
    if state.sent and not state.ended then
      state.rpc:notify("session/cancel", { sessionId = state.id })
      for request, pending in pairs(state.requests) do
        cancel_request(state.rpc, pending.id)
        state.requests[request] = nil
        run:resolved(request)
      end
    else
      state.process:kill()
      state.finish("interrupted")
    end
  end

  function api.submit(run, text, cwd, native_id, chosen, integration)
    local level = chosen.permissions or "default"
    if level ~= "default" and level ~= "full" then
      return run:finish("failed", name .. " cannot enforce this permissions setting · " .. chosen.permissions)
    end
    local shared = agent.servers and agent.servers(integration)
    private.learn({ server = integration and integration.server, servers = shared })
    local state = {
      servers = shared, run = run, requests = {}, tools = {}, serial = 0, prompt_seq = 0, inflight = 0,
      full = level == "full", allow_once = level == "full" and not agent.full_flag,
    }
    runs[run] = state

    local function finish(status, reason)
      if state.finished then return end
      runs[run] = nil
      for _, pending in pairs(state.requests) do cancel_request(state.rpc, pending.id) end
      state.finished, state.sent = true, false
      transcript.flush(state)
      run:finish(status, reason)
      if status == "completed" and flags.prompt_suggestions == true and run.from_draft
          and state.can_fork and state.id and not state.cancelled then
        start_suggestion(state)
      end
      local remaining = state.title_deadline and state.title_deadline - os.time() or 0
      if state.suggesting then remaining = math.max(remaining, 20) end
      if status == "completed" and remaining > 0 then
        state.process:close_after(remaining * 1000)
      else
        close(state, cleanup)
      end
      if agent.locate then agent.locate(state) end
    end

    state.finish = finish
    local function prompt(message, delivery, with_instructions)
      if not state.sent and not native_id and run.wants_title then state.title_deadline = os.time() + 45 end
      state.sent = true
      state.prompt_seq = state.prompt_seq + 1
      local seq = state.prompt_seq
      state.inflight = state.inflight + 1
      if delivery then
        state.delivery, state.delivery_seq = delivery, seq
      end
      local blocks = { { type = "text", text = message } }
      if with_instructions and integration and integration.instructions then
        local instructions = integration.instructions
        if agent.format_instructions then instructions = agent.format_instructions(instructions) end
        table.insert(blocks, {
          type = "text", text = instructions, annotations = { audience = { "assistant" } },
        })
      end
      state.rpc:request("session/prompt", { sessionId = state.id, prompt = blocks }, function(result, err)
        state.inflight = state.inflight - 1
        if state.finished then return end
        if state.cancelled then return finish("interrupted") end
        if seq < state.prompt_seq then
          if not err and result.stopReason == "end_turn" then
            transcript.flush(state)
            if state.delivery and state.delivery_seq == state.prompt_seq and not result.usage then
              accepted(state, true, cleanup)
            end
          end
          return
        end
        if err then
          if state.delivery and state.delivery_seq == seq then
            local done = state.delivery
            state.delivery, state.delivery_seq = nil, nil
            done(problem(name, err))
            if state.inflight > 0 then
              state.prompt_seq = seq - 1
              return
            end
            return finish("completed")
          end
          return finish("failed", problem(name, err))
        end
        if result.stopReason == "cancelled" then return finish("interrupted") end
        accepted(state, true, cleanup)
        if result.stopReason ~= "end_turn" then return finish("failed", name .. " stopped · " .. result.stopReason) end
        local function advance()
          state.ended = nil
          if not state.pending then return finish("completed") end
          local pending = state.pending
          state.pending = nil
          transcript.flush(state)
          prompt(pending.text, pending.done, true)
        end
        if state.pending and state.pending.waiting then state.ended = advance else advance() end
      end)
      run:progress("working")
    end
    state.prompt = prompt

    local function apply(index)
      local key = order[index]
      if not key then return prompt(text, nil, true) end
      local wanted = chosen[keys[key]]
      if key == agent.reasoning and not state.settings[key] then return apply(index + 1) end
      if not wanted or wanted == "current" or state.settings[key] == wanted then
        return apply(index + 1)
      end
      state.rpc:request("session/set_config_option", {
        sessionId = state.id, configId = key, value = wanted,
      }, function(result, err)
        if err then return finish("failed", problem(name, err)) end
        configure(state, result.configOptions)
        if state.settings[key] ~= wanted then
          return finish("failed", name .. " did not accept " .. key .. " · " .. wanted)
        end
        apply(index + 1)
      end)
    end

    run:progress("connecting")
    start(state, cwd, native_id, integration,
      function() apply(1) end, function(reason) finish("failed", reason) end)
  end

  return api
end

return function(agent)
  return {
    program = agent.program,
    capabilities = { history = true, interrupt = true, respond = true, steer = true },
    connect = function(_, flags) return connect(agent, flags) end,
  }
end
