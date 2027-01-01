local dispatcher = require("naive.rpc")
local worker = naive --[[@as Naive.Worker]]
local idle = require("naive.backends.idle")
local options = require("naive.backends.acp.options")
local suggestions = require("naive.backends.acp.suggestions")
local transcript = require("naive.backends.acp.transcript")
local empty = worker.json.decode("[]")

local function problem(name, err)
  if type(err.data) == "table" and type(err.data.message) == "string" then
    return err.data.message
  end
  return err.message or name .. " request failed"
end

local function servers(server)
  if not server then
    return empty
  end
  local names, env = {}, worker.json.decode("[]")
  for name in pairs(server.env) do
    names[#names + 1] = name
  end
  table.sort(names)
  for _, name in ipairs(names) do
    table.insert(env, { name = name, value = server.env[name] })
  end
  return { { name = "naive", command = server.command, args = server.args, env = env } }
end

local function usage_tokens(usage)
  if type(usage) ~= "table" then
    return nil
  end
  local input = type(usage.inputTokens) == "number" and usage.inputTokens or 0
  local output = type(usage.outputTokens) == "number" and usage.outputTokens or 0
  local cached_read = type(usage.cachedReadTokens) == "number" and usage.cachedReadTokens or 0
  local cached_write = type(usage.cachedWriteTokens) == "number" and usage.cachedWriteTokens or 0
  local total = type(usage.totalTokens) == "number" and usage.totalTokens or 0
  local tokens
  if total > 0 and total >= cached_read then
    tokens = total - cached_read
  elseif input + output + cached_write > 0 then
    tokens = input + cached_write + output
  end
  return tokens and tokens > 0 and tokens or nil
end

local function close_conv(conv, cleanup, kill)
  conv.suggestion = nil
  if not conv.closed then
    conv.closed = true
    if conv.process then
      if kill then
        conv.process:kill()
      else
        conv.process:close()
      end
      conv.process = nil
    end
  end
  suggestions.clean_fork(conv, cleanup)
end

local function cancel_request(rpc, id)
  rpc:reply(id, { outcome = { outcome = "cancelled" } })
end

local function connect(agent, flags)
  flags = flags or {}
  local name = agent.name
  local cleanup = agent.cleanup
  local perm_by_id, perm_by_mode
  if agent.permissions then
    perm_by_id, perm_by_mode = {}, {}
    for _, entry in ipairs(agent.permissions) do
      perm_by_id[entry.id] = entry
      if entry.mode then
        perm_by_mode[entry.mode] = entry.id
      end
    end
  end
  local keys = { model = "model", [agent.reasoning] = "reasoning" }
  if not perm_by_id then
    keys.mode = "mode"
  end
  local order = { "mode", "model", agent.reasoning }
  local api, conversations, runs, clock, catalog = {}, {}, {}, 0, {}
  local publish, described

  local function retire(limit)
    local now = os.time()
    idle.retire(conversations, function(conv, session)
      if not conv.turn and (conv.closed or not conv.process) then
        conversations[session] = nil
        return false
      end
      if conv.process and not conv.closed and not conv.turn then
        if limit ~= 0 and conv.suggestion and conv.suggestion.deadline <= now then
          suggestions.cancel(conv, cleanup, retire, true)
        end
        return true
      end
      return false
    end, function(conv)
      local title_rem = limit ~= 0 and conv.title_deadline and conv.title_deadline - now or 0
      local fork_rem = limit ~= 0 and conv.suggestion and conv.suggestion.deadline - now or 0
      local remaining = math.max(title_rem, fork_rem)
      if remaining > 0 then
        if not conv.closing_after then
          conv.closing_after = true
          conv.process:close_after(remaining * 1000)
        end
      else
        close_conv(conv, cleanup)
      end
    end, limit)
  end

  local function suggest_title(conv, title)
    if not conv.title_run or not conv.title_deadline or os.time() > conv.title_deadline then
      return
    end
    if type(title) ~= "string" or not title:find("%S") then
      return
    end
    if not conv.title_started then
      conv.early_title = title
      return
    end
    conv.title_run:title(title)
    if not conv.title_run.wants_title then
      conv.title_deadline, conv.title_run = nil, nil
      retire()
    end
  end

  local function accepted(turn, confirm_delivery)
    if turn.delivery and confirm_delivery ~= false then
      local done = turn.delivery
      turn.delivery, turn.delivery_seq = nil, nil
      done()
    end
    if turn.sent and not turn.started then
      turn.started = true
      local conv = turn.conv
      turn.run:started(conv.id)
      if conv.title_run == turn.run then
        conv.title_started = true
        if conv.early_title then
          local title = conv.early_title
          conv.early_title = nil
          suggest_title(conv, title)
        end
      end
    end
  end

  local function permission(conv, params, id)
    local turn = conv.turn
    if not turn or not turn.sent or turn.cancelled or turn.finished or conv.id ~= params.sessionId then
      return cancel_request(conv.rpc, id)
    end
    accepted(turn, turn.inflight == 1)
    local request = "permission-" .. id
    local actions, values = {}, {}
    local shortcuts = { allow_once = "approve", reject_once = "decline" }
    for _, option in ipairs(params.options) do
      if turn.allow_once and option.kind == "allow_once" and type(option.optionId) == "string" then
        return conv.rpc:reply(id, { outcome = { outcome = "selected", optionId = option.optionId } })
      end
      local action = shortcuts[option.kind] or ("choice-" .. option.optionId)
      if values[action] then
        action = "choice-" .. option.optionId
      end
      values[action] = option.optionId
      table.insert(actions, { id = action, label = option.name })
    end
    if #actions == 0 then
      return cancel_request(conv.rpc, id)
    end
    turn.requests[request] = { id = id, values = values }
    local tool = params.toolCall
    turn.run:request {
      id = request,
      kind = "approval",
      title = type(tool.title) == "string" and tool.title:find("%S") and tool.title or name .. " permission",
      description = type(tool.rawInput) == "table" and worker.json.encode(tool.rawInput) or nil,
      actions = actions,
      data = type(tool.toolCallId) == "string" and { item = "tool-" .. tool.toolCallId } or nil,
    }
  end

  function api.options(callback)
    publish = callback
    agent.discover(function(config)
      if not described then
        publish(options.merge_discovered(catalog, config, keys, agent))
      end
    end)
  end

  function api.retire()
    retire(0)
  end

  local function configure(conv, config)
    conv.settings = {}
    for _, option in ipairs(config or {}) do
      conv.settings[option.id] = option.currentValue
    end
    if publish and config then
      described = true
      publish(options.merge_config(catalog, config, keys, agent, conv.settings))
    end
  end

  local function start(conv, cwd, native_id, server, instructions, ready, fail)
    conv.tool_agent = agent.tool_agent
    local rpc, receive = dispatcher(function(message)
      if conv.process then
        conv.process:send(message)
      end
    end)
    rpc.jsonrpc, conv.rpc = "2.0", rpc
    local argv = { agent.program, "acp" }
    if conv.full and agent.full_flag then
      argv[#argv + 1] = agent.full_flag
    end
    conv.process = worker.spawn(argv, {
      cwd = cwd,
      on_message = function(message)
        if not conv.closed then
          receive(message)
        end
      end,
      on_exit = function(exit)
        suggestions.clean_fork(conv, cleanup)
        if conv.closed then
          return
        end
        conv.closed = true
        conv.process = nil
        conv.suggestion = nil
        if conv.turns then
          fail(exit.error or name .. " closed the connection")
        elseif conv.turn and not conv.turn.finished then
          conv.turn.finish("failed", exit.error or name .. " closed the connection")
        end
      end,
    })

    rpc:on("session/request_permission", function(params, id)
      permission(conv, params, id)
    end)
    rpc:on("session/update", function(params)
      if suggestions.handle_update(conv, params) then
        return
      end
      if params.sessionId ~= conv.id then
        return
      end
      local update = params.update
      local event = update.sessionUpdate
      if event == "session_info_update" then
        suggest_title(conv, update.title)
      elseif event == "usage_update" then
        local turn = conv.turn
        if turn and not turn.finished then
          local used, limit = update.used, update.size
          if type(used) == "number" and type(limit) == "number" and limit > 0 then
            turn.run:context(used, limit)
          end
          local turn_usage = agent.turn_usage and agent.turn_usage(update) or nil
          local tokens = usage_tokens(turn_usage)
          if tokens then
            turn.last_usage = tokens
          end
        end
      elseif event == "config_option_update" then
        configure(conv, update.configOptions)
        if not conv.applying and conv.last_run then
          options.report(conv, conv.last_run, keys, perm_by_mode)
        end
      elseif event == "available_commands_update" then
        local commands = {}
        local offered = worker.json.is_array(update.availableCommands) and update.availableCommands or {}
        for _, cmd in ipairs(offered) do
          local cmd_name = type(cmd) == "table" and type(cmd.name) == "string" and cmd.name:match("^%s*(.-)%s*$")
          if cmd_name and cmd_name ~= "" then
            local entry = { name = cmd_name }
            if type(cmd.description) == "string" and cmd.description ~= "" then
              entry.desc = cmd.description
            end
            if type(cmd.input) == "table" and type(cmd.input.hint) == "string" and cmd.input.hint ~= "" then
              entry.hint = cmd.input.hint
            end
            commands[#commands + 1] = entry
          end
        end
        local run = (conv.turn and conv.turn.run) or conv.last_run
        if run then
          run:signal { kind = "slash_commands", commands = commands }
        end
      elseif conv.turns then
        transcript.update(conv, update)
      elseif conv.turn and not conv.turn.finished and conv.turn.sent then
        local turn = conv.turn
        if event == "agent_message_chunk" or event == "agent_thought_chunk" or event == "tool_call" then
          accepted(turn, turn.inflight == 1)
        end
        transcript.update(turn, update)
      end
    end)

    rpc:request("initialize", {
      protocolVersion = 1,
      clientCapabilities = {},
      clientInfo = { name = "naive", version = worker.version },
    }, function(result, err)
      if conv.closed then
        return
      end
      if err then
        return fail(problem(name, err))
      end
      if result.protocolVersion ~= 1 then
        return fail(name .. " requires ACP version 1")
      end
      local meta = result._meta or {}
      conv.can_steer = meta.steering and meta.steering.supported
      local agent_caps = type(result.agentCapabilities) == "table" and result.agentCapabilities or {}
      local capabilities = agent_caps.sessionCapabilities or {}
      conv.can_fork = capabilities.fork ~= nil
      conv.can_close = capabilities.close ~= nil
      conv.can_system_prompt = agent.supports_system_prompt and agent.supports_system_prompt(agent_caps) == true
        or false
      local method = "session/new"
      if native_id then
        if not conv.turns and conv.turn then
          conv.turn.run:progress("resuming")
        end
        method = not conv.turns and capabilities.resume and "session/resume" or "session/load"
      end
      local function open(directory, retried)
        if conv.closed then
          return
        end
        local params = {
          cwd = directory,
          sessionId = native_id,
          mcpServers = servers(server),
        }
        if not conv.turns and conv.can_system_prompt and type(instructions) == "string" and agent.session_meta then
          params._meta = agent.session_meta(instructions)
        end
        rpc:request(method, params, function(response, failure)
          if conv.closed then
            return
          end
          if failure then
            local moved = agent.locate and native_id and type(failure.data) == "table" and failure.data.directory
            if not retried and type(moved) == "string" and moved ~= directory then
              return open(moved, true)
            end
            return fail(problem(name, failure))
          end
          local id = response.sessionId or native_id
          if type(id) ~= "string" or id == "" or (native_id and native_id ~= id) then
            return fail(name .. " returned an invalid session ID")
          end
          conv.id, conv.directory = id, directory
          if not conv.turns and conv.can_system_prompt then
            conv.instructions = instructions
          end
          if retried and conv.turn then
            conv.turn.run:directory(directory)
          end
          configure(conv, response.configOptions)
          ready()
        end)
      end
      open(cwd)
    end)
  end

  function api.respond(run, request, action)
    local turn = runs[run]
    local pending = turn and turn.requests[request]
    if not pending then
      return
    end
    turn.requests[request] = nil
    turn.conv.rpc:reply(pending.id, { outcome = { outcome = "selected", optionId = pending.values[action] } })
    run:resolved(request)
  end

  local function replay(id, done, cwd)
    local state = { id = id, turns = {}, is_instructions = agent.is_instructions }
    start(state, cwd, id, nil, nil, function()
      close_conv(state, cleanup)
      transcript.flush(state)
      done(state.turns)
    end, function(reason)
      close_conv(state, cleanup)
      done(nil, reason)
    end)
  end

  function api.history(id, done, cursor, limit, cwd)
    if not cwd then
      return done(nil, name .. " requires a UTF-8 project path")
    end
    if not agent.history then
      return replay(id, done, cwd)
    end
    agent.history(id, done, cursor, limit, cwd, function()
      replay(id, done, cwd)
    end)
  end

  function api.steer(run, text, done)
    local turn = runs[run]
    if not turn or not turn.started or turn.cancelled or turn.pending or turn.delivery then
      return done(name .. " cannot accept input right now")
    end
    if agent.steering == "prompt" then
      transcript.flush(turn)
      turn.prompt(text, done, false)
      return
    end
    local conv = turn.conv
    local pending = { text = text, done = done, waiting = conv.can_steer }
    turn.pending = pending
    if not conv.can_steer then
      return
    end
    conv.rpc:request("_session/steering", {
      sessionId = conv.id,
      prompt = { { type = "text", text = text } },
    }, function(result, err)
      if turn.cancelled or turn.finished then
        return
      end
      pending.waiting = false
      if err or result.outcome ~= "promptRequired" then
        turn.pending = nil
        if err then
          done(problem(name, err))
        elseif result.outcome == "injected" then
          transcript.flush(turn)
          done()
        else
          done(name .. " did not confirm delivery")
        end
      end
      if turn.ended then
        turn.ended()
      end
    end)
  end

  function api.interrupt(run)
    local turn = runs[run]
    if not turn or turn.cancelled then
      return
    end
    turn.cancelled = true
    local conv = turn.conv
    if turn.sent and not turn.ended then
      conv.rpc:notify("session/cancel", { sessionId = conv.id })
      for request, pending in pairs(turn.requests) do
        cancel_request(conv.rpc, pending.id)
        turn.requests[request] = nil
        run:resolved(request)
      end
    else
      close_conv(conv, cleanup, true)
      turn.finish("interrupted")
    end
  end

  function api.submit(run, text, cwd, native_id, chosen, integration)
    chosen = chosen or {}
    local level = chosen.permissions or "default"
    local perm, full
    if perm_by_id then
      if level == "default" and type(chosen.mode) == "string" and perm_by_mode[chosen.mode] then
        level = perm_by_mode[chosen.mode]
      end
      perm = perm_by_id[level]
      if not perm then
        return run:finish("failed", name .. " cannot enforce this permissions setting · " .. level)
      end
      full = perm.full == true
    else
      if level ~= "default" and level ~= "full" then
        return run:finish("failed", name .. " cannot enforce this permissions setting · " .. level)
      end
      full = level == "full"
    end
    local instructions = integration and integration.instructions or nil
    local server = integration and integration.server or nil
    local server_key = worker.json.encode(servers(server))
    local conv = conversations[run.session]
    local reusable = conv
      and conv.process
      and not conv.closed
      and not conv.closing_after
      and not conv.turn
      and native_id ~= nil
      and conv.id == native_id
      and conv.directory == cwd
      and conv.server_key == server_key
      and not (integration and integration.refresh)
      and (not agent.full_flag or conv.full == full)
      and (not conv.can_system_prompt or conv.instructions == instructions)
    if reusable then
      suggestions.cancel(conv, cleanup, retire, true)
    else
      if conv then
        close_conv(conv, cleanup)
      end
      conv = { full = full, server_key = server_key, settings = {} }
      conversations[run.session] = conv
    end
    clock = clock + 1
    conv.used = clock
    if not native_id and run.wants_title then
      conv.title_run, conv.title_deadline, conv.title_started, conv.early_title = run, os.time() + 45, false, nil
    end

    local turn = {
      conv = conv,
      run = run,
      tool_agent = agent.tool_agent,
      requests = {},
      tools = {},
      serial = 0,
      prompt_seq = 0,
      inflight = 0,
      tokens = 0,
      allow_once = full and not agent.full_flag,
    }
    conv.turn = turn
    runs[run] = turn

    local function finish(status, reason)
      if turn.finished then
        return
      end
      turn.finished = true
      if conv.turn == turn then
        conv.turn = nil
      end
      runs[run] = nil
      for _, pending in pairs(turn.requests) do
        cancel_request(conv.rpc, pending.id)
      end
      turn.requests = {}
      transcript.flush(turn)
      local total_tokens = (turn.tokens or 0) + (turn.last_usage or 0)
      if total_tokens > 0 then
        run:signal { kind = "token_usage", tokens = total_tokens }
      end
      run:finish(status, reason)
      if status == "failed" or turn.inflight > 0 or (turn.pending and turn.pending.waiting) then
        close_conv(conv, cleanup)
        return
      end
      if
        status == "completed"
        and flags.prompt_suggestions == true
        and run.from_draft
        and conv.can_fork
        and conv.id
        and not turn.cancelled
        and not conv.closed
      then
        suggestions.start(conv, run, agent, empty, cleanup, retire)
      end
      retire()
      if agent.locate then
        agent.locate { started = turn.started, id = conv.id, directory = conv.directory, run = run }
      end
    end

    turn.finish = finish
    local function prompt(message, delivery, with_instructions)
      if conv.closed or turn.cancelled or turn.finished then
        return
      end
      turn.sent = true
      turn.prompt_seq = turn.prompt_seq + 1
      local seq = turn.prompt_seq
      turn.inflight = turn.inflight + 1
      if delivery then
        turn.delivery, turn.delivery_seq = delivery, seq
      end
      local blocks = { { type = "text", text = message } }
      if with_instructions and instructions and not conv.can_system_prompt and conv.instructions ~= instructions then
        local text_rules = instructions
        if agent.format_instructions then
          text_rules = agent.format_instructions(text_rules)
        end
        table.insert(blocks, {
          type = "text",
          text = text_rules,
          annotations = { audience = { "assistant" } },
        })
        conv.instructions = instructions
      end
      conv.rpc:request("session/prompt", { sessionId = conv.id, prompt = blocks }, function(result, err)
        turn.inflight = turn.inflight - 1
        if turn.finished then
          return
        end
        if turn.cancelled then
          if not err and type(result) == "table" then
            local tokens = usage_tokens(result.usage)
            if tokens then
              turn.tokens = turn.tokens + tokens
              turn.last_usage = nil
            end
          end
          return finish("interrupted")
        end
        if seq < turn.prompt_seq then
          if err then
            turn.superseded_error = turn.superseded_error or problem(name, err)
          elseif result.stopReason == "end_turn" then
            turn.superseded_error = nil
            transcript.flush(turn)
            local tokens = usage_tokens(result.usage)
            if tokens then
              turn.tokens = turn.tokens + tokens
              turn.last_usage = nil
            end
            if turn.delivery and turn.delivery_seq == turn.prompt_seq and not result.usage then
              accepted(turn, true)
            end
          elseif result.stopReason ~= "cancelled" then
            turn.superseded_error = turn.superseded_error or (name .. " stopped · " .. result.stopReason)
          end
          return
        end
        if err then
          if turn.delivery and turn.delivery_seq == seq then
            local done = turn.delivery
            turn.delivery, turn.delivery_seq = nil, nil
            done(problem(name, err))
            if turn.inflight > 0 then
              turn.prompt_seq = seq - 1
              return
            end
            if turn.superseded_error then
              return finish("failed", turn.superseded_error)
            end
            return finish("completed")
          end
          return finish("failed", problem(name, err))
        end
        local tokens = usage_tokens(result.usage)
        if tokens then
          turn.tokens = turn.tokens + tokens
          turn.last_usage = nil
        end
        if result.stopReason == "cancelled" then
          return finish("interrupted")
        end
        accepted(turn, true)
        if result.stopReason ~= "end_turn" then
          return finish("failed", name .. " stopped · " .. result.stopReason)
        end
        local function advance()
          turn.ended = nil
          if not turn.pending then
            return finish("completed")
          end
          local pending = turn.pending
          turn.pending = nil
          transcript.flush(turn)
          prompt(pending.text, pending.done, false)
        end
        if turn.pending and turn.pending.waiting then
          turn.ended = advance
        else
          advance()
        end
      end)
      if delivery then
        run:progress("working")
      else
        accepted(turn, false)
      end
    end
    turn.prompt = prompt

    local function apply(index)
      if conv.closed or turn.cancelled or turn.finished then
        conv.applying = false
        return
      end
      local key = order[index]
      if not key then
        conv.applying = false
        conv.last_run = turn.run
        options.report(conv, turn.run, keys, perm_by_mode)
        return prompt(text, nil, true)
      end
      conv.applying = true
      local wanted
      if key == "mode" and perm then
        if perm.full then
          wanted = conv.settings.mode == "plan" and "default" or nil
        elseif perm.id == "default" then
          wanted = conv.settings.mode and perm.mode or nil
        else
          wanted = perm.mode
        end
      else
        wanted = chosen[keys[key]]
      end
      if key == agent.reasoning and not conv.settings[key] then
        return apply(index + 1)
      end
      if not wanted or wanted == "current" or conv.settings[key] == wanted then
        return apply(index + 1)
      end
      conv.rpc:request("session/set_config_option", {
        sessionId = conv.id,
        configId = key,
        value = wanted,
      }, function(result, err)
        if conv.closed or turn.cancelled or turn.finished then
          conv.applying = false
          return
        end
        if err then
          conv.applying = false
          return finish("failed", problem(name, err))
        end
        configure(conv, result.configOptions)
        if conv.settings[key] ~= wanted then
          conv.applying = false
          return finish("failed", name .. " did not accept " .. key .. " · " .. wanted)
        end
        apply(index + 1)
      end)
    end

    if reusable then
      return apply(1)
    end
    run:progress("connecting")
    start(conv, cwd, native_id, integration and integration.server, instructions, function()
      apply(1)
    end, function(reason)
      finish("failed", reason)
    end)
  end

  return api
end

return function(agent)
  return {
    program = agent.program,
    capabilities = { history = true, interrupt = true, respond = true, steer = true },
    connect = function(_, flags)
      return connect(agent, flags)
    end,
  }
end
