---@class Naive.CodexAction
---@field type string
---@field name? string
---@field query? string
---@field path? string

---@class Naive.CodexChange
---@field path? string
---@field diff? string
---@field kind? {type: string}

---@class Naive.CodexItem
---@field path? string
---@field server? string
---@field tool? string
---@field arguments? unknown
---@field result? {content: {type: string, text?: string, data?: string}[], structuredContent?: unknown}
---@field error? {message: string}
---@field changes? Naive.CodexChange[]
---@field command? string
---@field cwd? string
---@field status? string
---@field commandActions? Naive.CodexAction[]
---@field exitCode? integer
---@field durationMs? integer
---@field startedAtMs? integer
---@field completedAtMs? integer
---@field summary? string[]
---@field aggregatedOutput? string
---@field type string
---@field id string
---@field text? string
---@field content? {text?: string}[]

---@class Naive.CodexTurn
---@field durationMs? integer
---@field id string
---@field items Naive.CodexItem[]
---@field status string
---@field error? Naive.RpcError

---@class Naive.CodexEvent
---@field questions? {id: string, options?: {label: string}[]}[]
---@field threadId? string
---@field status? {type: string}
---@field turnId? string
---@field turn? Naive.CodexTurn
---@field willRetry? boolean
---@field requestId? Naive.RpcId
---@field item? Naive.CodexItem
---@field itemId? string
---@field delta? string
---@field summaryIndex? integer
---@field command? string
---@field serverName? string
---@field reason? string
---@field message? string
---@field error? Naive.RpcError
---@field changes? Naive.CodexChange[]
---@field permissions? table
---@field mode? string
---@field requestedSchema? {properties?: table}
---@field networkApprovalContext? {host?: string}
---@field grantRoot? string
---@field tokenUsage? {last?: {totalTokens?: integer, cachedInputTokens?: integer}, total?: {totalTokens?: integer}, modelContextWindow?: integer}

---@class Naive.CodexConfig
---@field developer? string
---@field questions? boolean
---@field workspace? table
---@field summary? string

---@class Naive.CodexOpening
---@field run Naive.Run
---@field cancelled? boolean
---@field cancel_retry? fun()

---@class Naive.CodexRequest
---@field id Naive.RpcId
---@field method string
---@field params Naive.CodexEvent

---@class Naive.CodexTurnState: Naive.CodexOpening
---@field turn? string
---@field last_total? integer
---@field tokens? integer
---@field activity? string
---@field cwd string
---@field early? { [1]: Naive.CodexEvent, [2]: Naive.RpcId?, [3]: string }[]
---@field requests table<string, Naive.CodexRequest>
---@field thoughts table<string, Naive.Thought>
---@field edits table<string, string> Titles of patches by item ID.

local worker = naive --[[@as Naive.Worker]]
local idle = require("naive.backends.idle")
local activity = require("naive.backends.activity")
local compaction = require("naive.backends.compaction")
local suggestions = require("naive.backends.suggestions")
local survey = require("naive.backends.questions")
local thinking = require("naive.backends.thinking")
local command = require("naive.backends.codex.command")
local image = require("naive.backends.codex.image")
local mcp = require("naive.backends.codex.mcp")
local edit = require("naive.backends.codex.edit")
local agents = require("naive.backends.codex.agents")
local history = require("naive.backends.codex.history")
local options = require("naive.backends.codex.options")

---@param method string
---@param params Naive.CodexEvent
---@param patch? string
---@return string?
local function description(method, params, patch)
  local network = type(params.networkApprovalContext) == "table" and params.networkApprovalContext.host
  local root = type(params.grantRoot) == "string" and " · and anything under " .. params.grantRoot or ""
  local labels = {
    ["item/commandExecution/requestApproval"] = type(network) == "string" and "Connect to " .. network
      or type(params.command) == "string" and params.command or "Run command",
    ["item/fileChange/requestApproval"] = (patch and patch:gsub("%s+", " ") or "Edit files") .. root,
    ["item/permissions/requestApproval"] = "Additional permissions"
      .. (type(params.permissions) == "table" and " · " .. worker.json.encode(params.permissions) or ""),
    ["mcpServer/elicitation/request"] = type(params.serverName) == "string" and params.serverName or "MCP",
  }
  local label = labels[method]
  if not label then return nil end
  local reason = type(params.reason) == "string" and params.reason or params.message
  return type(reason) == "string" and label .. " · " .. reason or label
end

---@param params Naive.CodexEvent
---@return boolean
local function only_consent(params)
  local schema = params.requestedSchema
  return params.mode == "form" and type(schema) == "table"
    and (type(schema.properties) ~= "table" or next(schema.properties) == nil)
end

---@param method string
---@param params Naive.CodexEvent
---@return Naive.RequestAction[]
local function actions(method, params)
  local decline = { id = "decline", label = "Decline" }
  local approve = { id = "approve", label = "Approve" }
  if method == "mcpServer/elicitation/request" then
    return only_consent(params) and { approve, decline } or { decline }
  elseif method == "item/permissions/requestApproval" and type(params.permissions) ~= "table" then
    return { decline }
  end
  return { approve, { id = "approve_session", label = "Approve for this session" }, decline }
end

---@param request {method: string, params: Naive.CodexEvent}
---@param action string
---@return table?
local function decision(request, action)
  local approved = action == "approve" or action == "approve_session"
  if not approved and action ~= "decline" then return nil end
  if request.method == "mcpServer/elicitation/request" then
    return {
      action = approved and "accept" or "decline",
      content = approved and {} or worker.json.null, _meta = worker.json.null,
    }
  elseif request.method == "item/permissions/requestApproval" then
    return {
      permissions = approved and request.params.permissions or {},
      scope = action == "approve_session" and "session" or "turn",
    }
  end
  local decisions = { approve = "accept", approve_session = "acceptForSession", decline = "decline" }
  return { decision = decisions[action] }
end

---@param err Naive.RpcError?
---@param fallback string
---@return string
local function error_message(err, fallback)
  return type(err) == "table" and type(err.message) == "string" and err.message or fallback
end

---@param rpc Naive.Rpc
---@param flags table<string, boolean>
---@return Naive.Handlers
local function connect(rpc, flags)
  ---@type table<integer, string>, table<integer, Naive.CodexOpening>, table<string, Naive.CodexTurnState>
  local threads, pending, active = {}, {}, {}
  ---@type Naive.CodexConfig
  local config = {}
  local api = {}

  local retiring = false
  local subscribed, clock = {}, 0

  local function subscribe(thread)
    local entry = subscribed[thread] or { id = thread, commands = {}, agents = {}, opening = 0 }
    idle.cancel(entry)
    clock = clock + 1
    entry.used = clock
    subscribed[thread] = entry
    return entry
  end

  local function forget(thread)
    local entry = subscribed[thread]
    if not entry then return end
    idle.cancel(entry)
    subscribed[thread] = nil
    for session, id in pairs(threads) do
      if id == thread then threads[session] = nil end
    end
  end

  local function release()
    idle.retire(subscribed, function(entry, thread)
      if active[thread] or entry.opening > 0 then return false end
      if retiring then return true end
      if entry.busy or next(entry.commands) or entry.sampling then return false end
      for _, agent in pairs(entry.agents) do
        if agent.spawn and agent.status == "running" then return false end
      end
      return true
    end, function(entry)
      forget(entry.id)
      rpc:request("thread/unsubscribe", { threadId = entry.id }, function() end)
    end, retiring and 0 or nil)
  end

  local function resume(params, callback)
    local entry = subscribed[params.threadId]
    if entry then
      idle.cancel(entry)
      entry.opening = entry.opening + 1
    end
    rpc:request("thread/resume", params, function(result, err)
      if entry then entry.opening = entry.opening - 1 end
      callback(result, err)
      if entry then release() end
    end)
  end

  function api.retire()
    retiring = true
    release()
  end

  ---@param ready fun()
  function api.initialize(ready)
    rpc:request("initialize", {
      capabilities = flags.prompt_suggestions and { experimentalApi = true } or nil,
      clientInfo = { name = "naive", title = "Naive", version = worker.version },
    }, function(result, err)
      if err or not result then error(error_message(err, "Failed to start Codex")) end
      rpc:notify("initialized", {})
      ready()
    end)
  end

  ---@param publish fun(options: Naive.OptionSpec[])
  function api.options(publish)
    options.describe(rpc, config, publish)
  end

  ---@param thread string
  ---@param done Naive.HistoryDone
  ---@param cursor? string
  ---@param limit integer
  ---@param cwd? string
  ---@param follow boolean
  function api.history(thread, done, cursor, limit, cwd, follow)
    if not follow then return history.load(rpc, thread, done, cursor, limit, cwd) end
    if active[thread] then return done(nil, "Codex thread is already active") end
    resume({ threadId = thread }, function(result, err)
      local child = type(result) == "table" and result.thread
      if type(child) ~= "table" or child.id ~= thread or child.ephemeral == true
          or not worker.json.is_array(child.turns) then
        return done(nil, error_message(err, "Could not resume Codex thread"))
      end
      local entry = subscribe(thread)
      if type(child.status) == "table" then entry.busy = child.status.type == "active" end
      local function finish(turns, reason)
        release()
        done(turns, reason)
      end
      local turns = {}
      for i, turn in ipairs(child.turns) do
        local running = i == #child.turns and turn.status == "inProgress"
        if running and type(turn.id) ~= "string" then return finish(nil, "Missing active turn ID") end
        local snapshot = history.decode(turn, cwd, running, entry)
        if not snapshot then return finish(nil, "Missing turn messages") end
        if running then
          return done(turns, nil, nil, function(run)
            threads[run.session] = thread
            active[thread] = { run = run, cwd = cwd, turn = turn.id, requests = {}, edits = {}, thoughts = {} }
            for _, item in ipairs(snapshot.items) do run:item(item) end
          end, snapshot.prompt, turn.id)
        end
        turns[#turns + 1] = snapshot
      end
      finish(turns)
    end)
  end

  ---@param p Naive.CodexEvent
  ---@param id Naive.RpcId?
  ---@param method string
  local function notification(p, id, method)
    local function unsupported()
      if id ~= nil then rpc:reject(id, -32601, "Request unsupported by Naive") end
    end
    local thread = type(p) == "table" and p.threadId
    if not thread then return unsupported() end
    local a = active[thread]
    local entry = subscribed[thread]
    if method == "thread/closed" and not a then return forget(thread) end
    if entry and method == "thread/status/changed" and type(p.status) == "table" then
      entry.busy = p.status.type == "active"
      if not a then release() end
    end
    if entry and id == nil and (method == "item/started" or method == "item/completed") then
      local item = p.item
      if type(item) == "table" and type(item.id) == "string" then
        if item.type == "commandExecution" then
          entry.commands[item.id] = method == "item/started" or nil
          if not a then release() end
        elseif (not a or a.turn and p.turnId ~= a.turn)
            and (item.type == "collabAgentToolCall" or item.type == "subAgentActivity") then
          agents(item, function() end, entry.agents)
          if not a then release() end
        end
      end
    end
    if not a then return unsupported() end
    if not a.turn then
      a.early[#a.early + 1] = { p, id, method }
      return
    end
    local run = a.run
    if method == "serverRequest/resolved" then
      for key, request in pairs(a.requests) do
        if request.id == p.requestId then
          a.requests[key] = nil
          run:resolved(key)
          break
        end
      end
      return
    end
    local turn = type(p.turn) == "table" and p.turn or {}
    local incoming = type(p.turnId) == "string" and p.turnId or turn.id
    if incoming ~= a.turn and not (not incoming and method == "mcpServer/elicitation/request") then
      return unsupported()
    end
    ---@param item Naive.CodexItem
    local function patch(item)
      local snapshot = edit(item)
      if snapshot then
        a.edits[snapshot.id] = snapshot.title
        run:item(snapshot)
      end
    end
    if id ~= nil then
      local key = worker.json.encode(id)
      if a.requests[key] then return end
      if method == "item/tool/requestUserInput" then
        local spec = survey.build(p.questions, "id", key)
        if not spec then
          unsupported()
          return run:notice("Unsupported Codex question format")
        end
        a.requests[key] = { id = id, method = method, params = p }
        return run:request(spec)
      end
      local label = description(method, p, type(p.itemId) == "string" and a.edits[p.itemId] or nil)
      if not label then
        unsupported()
        return run:notice("Unsupported request · " .. method)
      end
      a.requests[key] = { id = id, method = method, params = p }
      run:request({
        id = key,
        kind = "approval",
        title = "Approval",
        description = label,
        actions = actions(method, p),
        data = type(p.itemId) == "string" and { item = p.itemId } or nil,
      })
    elseif method == "item/reasoning/summaryTextDelta" then
      activity(a, nil)
      local key = p.itemId
      if type(key) == "string" and key:find("%S") and type(p.delta) == "string" then
        a.thoughts[key] = a.thoughts[key] or thinking.start(run, key)
        thinking.delta(run, key, a.thoughts[key], p.delta, p.summaryIndex)
      end
    elseif method == "item/reasoning/textDelta" or method == "item/reasoning/summaryPartAdded"
        or method == "item/plan/delta" or method == "thread/compacted" then
      activity(a, nil)
    elseif method == "item/agentMessage/delta" or method == "item/commandExecution/outputDelta" then
      if method == "item/agentMessage/delta" then activity(a, nil) end
      if type(p.itemId) == "string" and type(p.delta) == "string" then run:delta(p.itemId, p.delta) end
    elseif method == "item/started" or method == "item/completed" then
      local item = p.item
      if type(item) ~= "table" then return end
      if item.type == "contextCompaction" then
        if method == "item/started" then return activity(a, "compacting") end
        activity(a, nil)
        if type(item.id) == "string" and item.id:find("%S") then run:item(compaction(item.id)) end
        return
      end
      if (method == "item/started" and item.type ~= "userMessage")
          or item.type == "agentMessage" or item.type == "reasoning" then
        activity(a, nil)
      end
      if item.type == "reasoning" and type(item.id) == "string" and item.id:find("%S") then
        if method == "item/started" then
          a.thoughts[item.id] = a.thoughts[item.id] or thinking.start(run, item.id)
        else
          local snapshot = thinking.codex(item, a.thoughts[item.id])
          a.thoughts[item.id] = nil
          if snapshot then run:item(snapshot) end
        end
      elseif item.type == "collabAgentToolCall" or item.type == "subAgentActivity" then
        agents(item, function(snapshot) run:item(snapshot) end, entry.agents)
      elseif item.type == "commandExecution" then
        local snapshot = command(item)
        if snapshot then run:item(snapshot) end
      elseif item.type == "imageView" then
        local snapshot = image(item, a.cwd, method == "item/completed")
        if snapshot then run:item(snapshot) end
      elseif item.type == "mcpToolCall" then
        local snapshot = mcp(item)
        if snapshot then run:item(snapshot) end
      elseif item.type == "fileChange" then
        patch(item)
      elseif item.type == "agentMessage" and type(item.id) == "string" and item.id:find("%S") then
        if method == "item/started" then
          run:item({ id = item.id, kind = "message", status = "running" })
        elseif type(item.text) == "string" then
          run:final(item.id, item.text)
        end
      end
    elseif method == "item/fileChange/patchUpdated" then
      patch({ id = p.itemId, type = "fileChange", status = "inProgress", changes = p.changes })
    elseif method == "thread/tokenUsage/updated" then
      local usage = type(p.tokenUsage) == "table" and p.tokenUsage or {}
      local used, limit = type(usage.last) == "table" and usage.last.totalTokens, usage.modelContextWindow
      local total = type(usage.total) == "table" and usage.total.totalTokens
      local cached = type(usage.last) == "table" and usage.last.cachedInputTokens
      if type(total) == "number" and total ~= a.last_total and type(used) == "number"
          and type(cached) == "number" and used >= cached then
        a.last_total, a.tokens = total, (a.tokens or 0) + used - cached
      end
      if type(used) == "number" and type(limit) == "number" and limit > 0 then run:context(used, limit) end
    elseif method == "error" then
      if p.willRetry == true then return activity(a, "reconnecting") end
      activity(a, nil)
      run:notice(error_message(p.error, "Codex error"))
    elseif method == "turn/completed" then
      active[thread] = nil
      local sample = not retiring and flags.prompt_suggestions and run.from_draft and turn.status == "completed"
      if sample then entry.sampling = a.turn end
      release()
      if a.tokens then run:signal { kind = "token_usage", tokens = a.tokens } end
      if turn.status == "completed" or turn.status == "interrupted" then
        run:finish(turn.status, nil, turn.durationMs)
        if sample then
          rpc:request("thread/sample", {
            threadId = thread, expectedTurnId = a.turn, turnTrigger = "automation", effort = "low",
            prompt = suggestions.prompt,
          }, function(result)
            if entry.sampling == a.turn then
              entry.sampling = nil
              release()
            end
            if type(result) == "table" and result.sourceTurnId == a.turn and type(result.text) == "string" then
              run:signal { kind = "prompt_suggestion", text = result.text }
            end
          end)
        end
      else
        run:finish("failed", error_message(turn.error, "Turn failed"), turn.durationMs)
      end
    end
  end
  rpc:on("*", notification)

  ---@param run Naive.Run
  ---@param text string
  ---@param done fun(error?: string)
  function api.steer(run, text, done)
    local thread = threads[run.session]
    local a = active[thread]
    if not a or a.run ~= run or not a.turn then return done("Turn is no longer active") end
    rpc:request("turn/steer", {
      threadId = thread, expectedTurnId = a.turn, input = { { type = "text", text = text } },
    }, function(result, err)
      if err or type(result) ~= "table" or result.turnId ~= a.turn then
        return done(error_message(err, "Codex did not confirm the active turn"))
      end
      done()
    end)
  end

  ---@param run Naive.Run
  function api.interrupt(run)
    local thread = threads[run.session]
    local a = active[thread]
    local opening = pending[run.session]
    if opening and opening.run == run then
      opening.cancelled = true
      if opening.cancel_retry then
        local cancel = opening.cancel_retry
        opening.cancel_retry = nil
        pending[run.session] = nil
        cancel()
        run:finish("interrupted")
      end
    elseif a and a.run == run and not a.turn then
      a.cancelled = true
    elseif a and a.run == run then
      rpc:request("turn/interrupt", { threadId = thread, turnId = a.turn }, function(_, err)
        if err then run:notice("Could not interrupt turn · " .. error_message(err, "Unknown error")) end
      end)
    end
  end

  ---@param run Naive.Run
  ---@param key string
  ---@param action string
  ---@param text? string
  function api.respond(run, key, action, text)
    local a = active[threads[run.session]]
    local request = a and a.run == run and a.requests[key]
    if not request then return end
    if request.method == "item/tool/requestUserInput" then
      local answers = survey.answers(request.params.questions, "id", action, text)
      a.requests[key] = nil
      run:resolved(key)
      return rpc:reply(request.id, { answers = answers or {} })
    end
    local result = decision(request, action)
    if not result then return end
    a.requests[key] = nil
    rpc:reply(request.id, result)
    run:resolved(key)
  end

  ---@param run Naive.Run
  ---@param thread string
  ---@param text string
  ---@param chosen table<string, string>
  ---@param cwd string
  local function start_turn(run, thread, text, chosen, cwd)
    ---@type Naive.CodexTurnState
    local a = { run = run, cwd = cwd, early = {}, requests = {}, edits = {}, thoughts = {} }
    subscribe(thread)
    active[thread] = a
    local params = options.turn(chosen, config)
    params.cwd = cwd
    params.threadId, params.input = thread, { { type = "text", text = text } }
    rpc:request("turn/start", params, function(result, err)
      local id = type(result) == "table" and type(result.turn) == "table" and result.turn.id
      if type(id) ~= "string" or id == "" then
        active[thread] = nil
        release()
        return run:finish("failed", error_message(err, "Codex did not return a turn ID"))
      end
      a.turn = id
      run:started(thread, id)
      for _, m in ipairs(a.early) do notification(m[1], m[2], m[3]) end
      a.early = nil
      if a.cancelled then api.interrupt(run) end
    end)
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
    local session = run.session
    if native_id and active[native_id] and active[native_id].run.session ~= session then
      return run:finish("failed", "Codex thread is already active in another session")
    end
    if native_id and threads[session] == native_id and not (integration and integration.refresh) then
      return start_turn(run, native_id, text, chosen, cwd)
    end
    threads[session] = nil
    local params = options.thread(chosen)
    params.cwd = cwd
    params.config = {}
    if config.questions ~= false then params.config["features.default_mode_request_user_input"] = true end
    if integration then
      if integration.server then params.config["mcp_servers.naive"] = integration.server end
      if integration.instructions then
        params.developerInstructions = (config.developer and config.developer .. "\n\n" or "")
          .. integration.instructions
      end
    end
    if native_id then
      params.threadId, params.excludeTurns = native_id, true
    else
      params.ephemeral = false
    end
    ---@type Naive.CodexOpening
    local opening = { run = run }
    pending[session] = opening
    ---@param result table?
    ---@param err Naive.RpcError?
    local function opened(result, err)
      pending[session] = nil
      ---@type {id: string, ephemeral?: boolean}?
      local thread = type(result) == "table" and result.thread or nil
      local id = type(thread) == "table" and thread.id
      if not thread or type(id) ~= "string" then
        return run:finish("failed", error_message(err, "Codex did not return a thread ID"))
      end
      if id == "" or thread.ephemeral == true or (native_id and id ~= native_id)
          or (active[id] and active[id].run.session ~= session) then
        return run:finish("failed", "Codex did not confirm the requested thread")
      end
      threads[session] = id
      if opening.cancelled then
        subscribe(id)
        release()
        return run:finish("interrupted")
      end
      start_turn(run, id, text, chosen, cwd)
    end
    if not native_id then return rpc:request("thread/start", params, opened) end
    resume(params, function(result, err)
      local message = error_message(err, "")
      if message ~= "thread " .. native_id .. " already has an active writer"
          and message ~= "thread " .. native_id .. " is closing; retry thread/resume after the thread is closed" then
        return opened(result, err)
      end
      if opening.cancelled then
        pending[session] = nil
        return run:finish("interrupted")
      end
      opening.cancel_retry = worker.after(500, function()
        opening.cancel_retry = nil
        if opening.cancelled then
          pending[session] = nil
          return run:finish("interrupted")
        end
        resume(params, opened)
      end)
    end)
  end
  return api
end

---@type Naive.Backend
local backend = {
  connect = connect,
  command = { "codex", "app-server", "--stdio", "-c", "thread_unload_delay_secs=0" },
  capabilities = { history = true, interrupt = true, steer = true, respond = true },
}

return backend
