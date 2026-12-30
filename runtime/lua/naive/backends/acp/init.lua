local dispatcher = require("naive.rpc")
local worker = naive --[[@as Naive.Worker]]
local transcript = require("naive.backends.acp.transcript")
local empty = worker.json.decode("[]")
local IDLE_LIMIT = 4
local suggestion_prompt = "Predict what the user would type next in their language and style. "
  .. "Return only their message in fewer than 20 words, or nothing if there is no clear next step. "
  .. "Ignore automated messages. Do not use tools."

local function problem(name, err)
  if type(err.data) == "table" and type(err.data.message) == "string" then return err.data.message end
  return err.message or name .. " request failed"
end

local function servers(server)
  if not server then return empty end
  local names, env = {}, worker.json.decode("[]")
  for name in pairs(server.env) do names[#names + 1] = name end
  table.sort(names)
  for _, name in ipairs(names) do
    table.insert(env, { name = name, value = server.env[name] })
  end
  return { { name = "naive", command = server.command, args = server.args, env = env } }
end

local function permission_spec(agent)
  if agent.permissions then
    local choices = {}
    for _, entry in ipairs(agent.permissions) do
      choices[#choices + 1] = { id = entry.id, label = entry.label, detail = entry.detail }
    end
    return { id = "permissions", name = "Permissions", default = "default", strict = true, choices = choices }
  end
  return {
    id = "permissions", name = "Permissions", default = "default", strict = true,
    choices = {
      { id = "default", label = "Agent rules", detail = "Show approval requests from " .. agent.name },
      { id = "full", label = "Full access", detail = agent.full_detail },
    },
  }
end

local function has_choice(choices, id)
  if type(id) ~= "string" then return false end
  for _, choice in ipairs(choices) do
    if choice.id == id then return true end
  end
  return false
end

local function acp_choices(option, with_current)
  local choices = {}
  if with_current then
    choices[1] = { id = "current", label = "Current " .. option.name:lower() }
  end
  for _, entry in ipairs(type(option.options) == "table" and option.options or {}) do
    for _, value in ipairs(entry.options or { entry }) do
      if type(value.value) == "string" then
        choices[#choices + 1] = { id = value.value, label = value.name, detail = value.description }
      end
    end
  end
  return choices
end

local function catalog_specs(catalog, agent)
  local specs = {}
  for _, id in ipairs({ "model", "reasoning", "mode" }) do
    if catalog[id] then specs[#specs + 1] = catalog[id] end
  end
  specs[#specs + 1] = permission_spec(agent)
  return specs
end

local function merge_discovered(catalog, discovered, keys, agent)
  if agent.nested_reasoning then
    for _, spec in ipairs(discovered or {}) do
      if spec.id and type(spec.choices) == "table" and #spec.choices > 0 then
        catalog[spec.id] = spec
      end
    end
    return catalog_specs(catalog, agent)
  end
  for _, option in ipairs(discovered or {}) do
    local id = keys[option.id]
    if id and option.type == "select" then
      local choices = acp_choices(option, true)
      if #choices > 0 then
        catalog[id] = { id = id, name = option.name, default = "current", choices = choices }
      end
    end
  end
  return catalog_specs(catalog, agent)
end

local function merge_config(catalog, config, keys, agent, settings)
  local incoming = {}
  for _, option in ipairs(config or {}) do
    local id = keys[option.id]
    if id and option.type == "select" and type(option.options) == "table" then
      incoming[id] = option
    end
  end
  if not agent.nested_reasoning then
    if next(incoming) ~= nil then
      for _, id in ipairs({ "model", "reasoning", "mode" }) do
        local option = incoming[id]
        if option then
          local choices = acp_choices(option, true)
          catalog[id] = #choices > 0
            and { id = id, name = option.name, default = "current", choices = choices }
            or nil
        else
          catalog[id] = nil
        end
      end
    end
    return catalog_specs(catalog, agent)
  end

  local model_opt = incoming.model
  if model_opt then
    local prev_by_id = {}
    if catalog.model then
      for _, choice in ipairs(catalog.model.choices) do prev_by_id[choice.id] = choice end
    end
    local choices = acp_choices(model_opt, false)
    if #choices > 0 then
      for _, choice in ipairs(choices) do
        local prev = prev_by_id[choice.id]
        if prev and prev.options then choice.options = prev.options end
      end
      local prev_default = catalog.model and catalog.model.default
      local default = has_choice(choices, prev_default) and prev_default
        or has_choice(choices, model_opt.currentValue) and model_opt.currentValue
        or choices[1].id
      catalog.model = { id = "model", name = model_opt.name, default = default, choices = choices }
    end
  end

  local reasoning_opt = incoming.reasoning
  local active_model = (model_opt and model_opt.currentValue) or (settings and settings.model)
  local target
  if catalog.model and type(active_model) == "string" then
    for _, choice in ipairs(catalog.model.choices) do
      if choice.id == active_model then
        target = choice
        break
      end
    end
  end
  if target then
    if reasoning_opt then
      local choices = acp_choices(reasoning_opt, false)
      if #choices > 0 then
        local prev = target.options and target.options[1]
        local prev_default = prev and prev.default
        local default = has_choice(choices, prev_default) and prev_default
          or has_choice(choices, reasoning_opt.currentValue) and reasoning_opt.currentValue
          or choices[1].id
        target.options = {
          { id = "reasoning", name = reasoning_opt.name, default = default, choices = choices },
        }
      end
    elseif model_opt then
      target.options = nil
    end
    catalog.reasoning = nil
  elseif reasoning_opt and not catalog.model then
    local choices = acp_choices(reasoning_opt, false)
    if #choices > 0 then
      local prev_default = catalog.reasoning and catalog.reasoning.default
      local default = has_choice(choices, prev_default) and prev_default
        or has_choice(choices, reasoning_opt.currentValue) and reasoning_opt.currentValue
        or choices[1].id
      catalog.reasoning = { id = "reasoning", name = reasoning_opt.name, default = default, choices = choices }
    end
  end

  local mode_opt = incoming.mode
  if mode_opt then
    local choices = acp_choices(mode_opt, false)
    if #choices > 0 then
      local prev_default = catalog.mode and catalog.mode.default
      local default = has_choice(choices, prev_default) and prev_default
        or has_choice(choices, mode_opt.currentValue) and mode_opt.currentValue
        or choices[1].id
      catalog.mode = { id = "mode", name = mode_opt.name, default = default, choices = choices }
    end
  end

  return catalog_specs(catalog, agent)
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

local function usage_tokens(usage)
  if type(usage) ~= "table" then return nil end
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

local function clean_fork(conv, cleanup, fork_id)
  local forks = conv.forks
  if not forks then return end
  if fork_id then
    if not forks[fork_id] then return end
    forks[fork_id] = nil
    if cleanup then cleanup(fork_id) end
    return
  end
  conv.forks = nil
  if not cleanup then return end
  for id in pairs(forks) do cleanup(id) end
end

local function close_conv(conv, cleanup, kill)
  conv.suggestion = nil
  if not conv.closed then
    conv.closed = true
    if conv.process then
      if kill then conv.process:kill() else conv.process:close() end
      conv.process = nil
    end
  end
  clean_fork(conv, cleanup)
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
      if entry.mode then perm_by_mode[entry.mode] = entry.id end
    end
  end
  local keys = { model = "model", [agent.reasoning] = "reasoning" }
  if not perm_by_id then keys.mode = "mode" end
  local order = { "mode", "model", agent.reasoning }
  local api, conversations, runs, clock, catalog = {}, {}, {}, 0, {}
  local publish, described, cancel_suggestion

  local function retire(limit)
    local now = os.time()
    local idle = {}
    for session, conv in pairs(conversations) do
      if not conv.turn and (conv.closed or not conv.process) then
        conversations[session] = nil
      elseif conv.process and not conv.closed and not conv.turn then
        if limit ~= 0 and conv.suggestion and conv.suggestion.deadline <= now then
          cancel_suggestion(conv, true)
        end
        idle[#idle + 1] = conv
      end
    end
    table.sort(idle, function(a, b) return a.used > b.used end)
    for i = (limit or IDLE_LIMIT) + 1, #idle do
      local conv = idle[i]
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
    end
  end

  local function suggest_title(conv, title)
    if not conv.title_run or not conv.title_deadline or os.time() > conv.title_deadline then return end
    if type(title) ~= "string" or not title:find("%S") then return end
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
      if values[action] then action = "choice-" .. option.optionId end
      values[action] = option.optionId
      table.insert(actions, { id = action, label = option.name })
    end
    if #actions == 0 then return cancel_request(conv.rpc, id) end
    turn.requests[request] = { id = id, values = values }
    local tool = params.toolCall
    turn.run:request({
      id = request, kind = "approval", title = type(tool.title) == "string" and tool.title:find("%S") and tool.title or name .. " permission",
      description = type(tool.rawInput) == "table" and worker.json.encode(tool.rawInput) or nil,
      actions = actions,
      data = type(tool.toolCallId) == "string" and { item = "tool-" .. tool.toolCallId } or nil,
    })
  end

  function api.options(callback)
    publish = callback
    agent.discover(function(config)
      if not described then publish(merge_discovered(catalog, config, keys, agent)) end
    end)
  end

  function api.retire()
    retire(0)
  end

  local function report_options(conv, run)
    if not run then return end
    local values, any = {}, false
    for acp_key, option_id in pairs(keys) do
      local value = conv.settings[acp_key]
      if type(value) == "string" and value:find("%S") then
        values[option_id] = value
        any = true
      end
    end
    if perm_by_mode then
      local permission = conv.full and "full" or perm_by_mode[conv.settings.mode]
      if permission then
        values.permissions = permission
        any = true
      end
    end
    if any then run:options(values) end
  end

  local function configure(conv, config)
    conv.settings = {}
    for _, option in ipairs(config or {}) do conv.settings[option.id] = option.currentValue end
    if publish and config then
      described = true
      publish(merge_config(catalog, config, keys, agent, conv.settings))
    end
  end

  local function close_fork(conv, fork_id, quiet)
    if fork_id and conv.can_close and not conv.closed then
      conv.rpc:request("session/close", { sessionId = fork_id }, function()
        clean_fork(conv, cleanup, fork_id)
        retire()
      end)
    else
      clean_fork(conv, cleanup, fork_id)
      if not quiet then retire() end
    end
  end

  cancel_suggestion = function(conv, quiet)
    local suggestion = conv.suggestion
    if not suggestion then return end
    conv.suggestion = nil
    local fork_id = suggestion.fork_id
    suggestion.fork_id = nil
    if fork_id and not conv.closed then
      if not suggestion.aborted then
        suggestion.aborted = true
        conv.rpc:notify("session/cancel", { sessionId = fork_id })
      end
      close_fork(conv, fork_id, quiet)
    end
  end

  local function start_suggestion(conv, run)
    local suggestion = { run = run, parts = {}, aborted = false, deadline = os.time() + 20 }
    conv.suggestion = suggestion
    local function done(text)
      if conv.suggestion ~= suggestion then return end
      conv.suggestion = nil
      if not conv.turn and type(text) == "string" and text:find("%S") then
        suggestion.run:signal { kind = "prompt_suggestion", text = text }
      end
      local fork_id = suggestion.fork_id
      suggestion.fork_id = nil
      close_fork(conv, fork_id)
    end
    conv.rpc:request("session/fork", {
      cwd = conv.directory, sessionId = conv.id, mcpServers = empty,
    }, function(response, err)
      if err or conv.closed or type(response) ~= "table" or type(response.sessionId) ~= "string" then
        return done()
      end
      local fork_id = response.sessionId
      conv.forks = conv.forks or {}
      conv.forks[fork_id] = true
      if conv.suggestion ~= suggestion then
        return close_fork(conv, fork_id)
      end
      suggestion.fork_id = fork_id
      local function ask()
        conv.rpc:request("session/prompt", {
          sessionId = fork_id, prompt = { { type = "text", text = suggestion_prompt } },
        }, function(result, failure)
          if conv.suggestion ~= suggestion then return end
          if failure or suggestion.aborted or type(result) ~= "table" or result.stopReason ~= "end_turn" then
            return done()
          end
          done(table.concat(suggestion.parts))
        end)
      end
      local level = lowest_reasoning(response.configOptions, agent.reasoning)
      if level then
        conv.rpc:request("session/set_config_option", {
          sessionId = fork_id, configId = agent.reasoning, value = level,
        }, function()
          if not conv.closed and conv.suggestion == suggestion then ask() end
        end)
      else
        ask()
      end
    end)
  end

  local function start(conv, cwd, native_id, server, instructions, ready, fail)
    conv.program = agent.program
    local rpc, receive = dispatcher(function(message)
      if conv.process then conv.process:send(message) end
    end)
    rpc.jsonrpc, conv.rpc = "2.0", rpc
    local argv = { agent.program, "acp" }
    if conv.full and agent.full_flag then argv[#argv + 1] = agent.full_flag end
    conv.process = worker.spawn(argv, {
      cwd = cwd,
      on_message = function(message)
        if not conv.closed then receive(message) end
      end,
      on_exit = function(exit)
        clean_fork(conv, cleanup)
        if conv.closed then return end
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

    rpc:on("session/request_permission", function(params, id) permission(conv, params, id) end)
    rpc:on("session/update", function(params)
      local suggestion = conv.suggestion
      if suggestion and suggestion.fork_id and params.sessionId == suggestion.fork_id then
        local update = params.update
        local event = update.sessionUpdate
        if event == "agent_message_chunk" then
          local block = update.content
          if type(block) == "table" and block.type == "text" and type(block.text) == "string" then
            suggestion.parts[#suggestion.parts + 1] = block.text
          end
        elseif event == "tool_call" and not suggestion.aborted then
          suggestion.aborted = true
          conv.rpc:notify("session/cancel", { sessionId = suggestion.fork_id })
        end
        return
      end
      if params.sessionId ~= conv.id then return end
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
          local meta = type(update._meta) == "table" and update._meta.antigravity or nil
          local turn_usage = type(meta) == "table" and meta.turnUsage or nil
          local tokens = usage_tokens(turn_usage)
          if tokens then turn.last_usage = tokens end
        end
      elseif event == "config_option_update" then
        configure(conv, update.configOptions)
        if not conv.applying and conv.last_run then report_options(conv, conv.last_run) end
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
      protocolVersion = 1, clientCapabilities = {}, clientInfo = { name = "naive", version = worker.version },
    }, function(result, err)
      if conv.closed then return end
      if err then return fail(problem(name, err)) end
      if result.protocolVersion ~= 1 then return fail(name .. " requires ACP version 1") end
      local meta = result._meta or {}
      conv.can_steer = meta.steering and meta.steering.supported
      local agent_caps = type(result.agentCapabilities) == "table" and result.agentCapabilities or {}
      local capabilities = agent_caps.sessionCapabilities or {}
      conv.can_fork = capabilities.fork ~= nil
      conv.can_close = capabilities.close ~= nil
      local agent_meta = type(agent_caps._meta) == "table" and agent_caps._meta or {}
      local antigravity_meta = type(agent_meta.antigravity) == "table" and agent_meta.antigravity or {}
      local system_prompt = type(antigravity_meta.systemPrompt) == "table" and antigravity_meta.systemPrompt or {}
      conv.can_system_prompt = system_prompt.append == true
      local method = "session/new"
      if native_id then
        if not conv.turns and conv.turn then conv.turn.run:progress("resuming") end
        method = not conv.turns and capabilities.resume and "session/resume" or "session/load"
      end
      local function open(directory, retried)
        if conv.closed then return end
        local params = {
          cwd = directory, sessionId = native_id, mcpServers = servers(server),
        }
        if not conv.turns and conv.can_system_prompt and type(instructions) == "string" then
          params._meta = { antigravity = { systemPrompt = { append = instructions } } }
        end
        rpc:request(method, params, function(response, failure)
          if conv.closed then return end
          if failure then
            local moved = agent.locate and native_id and type(failure.data) == "table" and failure.data.directory
            if not retried and type(moved) == "string" and moved ~= directory then return open(moved, true) end
            return fail(problem(name, failure))
          end
          local id = response.sessionId or native_id
          if type(id) ~= "string" or id == "" or (native_id and native_id ~= id) then
            return fail(name .. " returned an invalid session ID")
          end
          conv.id, conv.directory = id, directory
          if not conv.turns and conv.can_system_prompt then conv.instructions = instructions end
          if retried and conv.turn then conv.turn.run:directory(directory) end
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
    if not pending then return end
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
    if not cwd then return done(nil, name .. " requires a UTF-8 project path") end
    if not agent.history then return replay(id, done, cwd) end
    agent.history(id, done, cursor, limit, cwd, function() replay(id, done, cwd) end)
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
    if not conv.can_steer then return end
    conv.rpc:request("_session/steering", {
      sessionId = conv.id, prompt = { { type = "text", text = text } },
    }, function(result, err)
      if turn.cancelled or turn.finished then return end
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
      if turn.ended then turn.ended() end
    end)
  end

  function api.interrupt(run)
    local turn = runs[run]
    if not turn or turn.cancelled then return end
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
      cancel_suggestion(conv, true)
    else
      if conv then close_conv(conv, cleanup) end
      conv = { full = full, server_key = server_key, settings = {} }
      conversations[run.session] = conv
    end
    clock = clock + 1
    conv.used = clock
    if not native_id and run.wants_title then
      conv.title_run, conv.title_deadline, conv.title_started, conv.early_title = run, os.time() + 45, false, nil
    end

    local turn = {
      conv = conv, run = run, program = agent.program,
      requests = {}, tools = {}, serial = 0, prompt_seq = 0, inflight = 0, tokens = 0,
      allow_once = full and not agent.full_flag,
    }
    conv.turn = turn
    runs[run] = turn

    local function finish(status, reason)
      if turn.finished then return end
      turn.finished = true
      if conv.turn == turn then conv.turn = nil end
      runs[run] = nil
      for _, pending in pairs(turn.requests) do cancel_request(conv.rpc, pending.id) end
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
      if status == "completed" and flags.prompt_suggestions == true and run.from_draft
          and conv.can_fork and conv.id and not turn.cancelled and not conv.closed then
        start_suggestion(conv, run)
      end
      retire()
      if agent.locate then
        agent.locate({ started = turn.started, id = conv.id, directory = conv.directory, run = run })
      end
    end

    turn.finish = finish
    local function prompt(message, delivery, with_instructions)
      if conv.closed or turn.cancelled or turn.finished then return end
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
        if agent.format_instructions then text_rules = agent.format_instructions(text_rules) end
        table.insert(blocks, {
          type = "text", text = text_rules, annotations = { audience = { "assistant" } },
        })
        conv.instructions = instructions
      end
      conv.rpc:request("session/prompt", { sessionId = conv.id, prompt = blocks }, function(result, err)
        turn.inflight = turn.inflight - 1
        if turn.finished then return end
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
        if result.stopReason == "cancelled" then return finish("interrupted") end
        accepted(turn, true)
        if result.stopReason ~= "end_turn" then return finish("failed", name .. " stopped · " .. result.stopReason) end
        local function advance()
          turn.ended = nil
          if not turn.pending then return finish("completed") end
          local pending = turn.pending
          turn.pending = nil
          transcript.flush(turn)
          prompt(pending.text, pending.done, false)
        end
        if turn.pending and turn.pending.waiting then turn.ended = advance else advance() end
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
        report_options(conv, turn.run)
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
      if key == agent.reasoning and not conv.settings[key] then return apply(index + 1) end
      if not wanted or wanted == "current" or conv.settings[key] == wanted then
        return apply(index + 1)
      end
      conv.rpc:request("session/set_config_option", {
        sessionId = conv.id, configId = key, value = wanted,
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
    start(conv, cwd, native_id, integration and integration.server, instructions,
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
