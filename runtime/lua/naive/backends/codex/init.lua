---@class Naive.CodexAction
---@field type string
---@field name? string
---@field query? string
---@field path? string

---@class Naive.CodexItem
---@field command? string
---@field cwd? string
---@field status? string
---@field commandActions? Naive.CodexAction[]
---@field exitCode? integer
---@field durationMs? integer
---@field aggregatedOutput? string
---@field type string
---@field id string
---@field text? string
---@field content? {text?: string}[]

---@class Naive.CodexTurn
---@field id string
---@field items Naive.CodexItem[]
---@field status string
---@field error? Naive.RpcError

---@class Naive.CodexEvent
---@field threadId? string
---@field turnId? string
---@field turn? Naive.CodexTurn
---@field requestId? Naive.RpcId
---@field item? Naive.CodexItem
---@field itemId? string
---@field delta? string
---@field command? string
---@field serverName? string
---@field reason? string
---@field message? string
---@field error? Naive.RpcError

---@class Naive.CodexOpening
---@field run Naive.Run
---@field cancelled? boolean

---@class Naive.CodexTurnState: Naive.CodexOpening
---@field turn? string
---@field early? { [1]: Naive.CodexEvent, [2]: Naive.RpcId?, [3]: string }[]
---@field requests table<string, {id: Naive.RpcId, method: string}>

local worker = naive --[[@as Naive.Worker]]
local command = require("naive.backends.codex.command")
local history = require("naive.backends.codex.history")
---@param method string
---@param params Naive.CodexEvent
---@return string?
local function description(method, params)
  local labels = {
    ["item/commandExecution/requestApproval"] = type(params.command) == "string" and params.command or "Run command",
    ["item/fileChange/requestApproval"] = "Edit files",
    ["item/permissions/requestApproval"] = "Additional permissions",
    ["mcpServer/elicitation/request"] = type(params.serverName) == "string" and params.serverName or "MCP",
  }
  local label = labels[method]
  if not label then return nil end
  local reason = type(params.reason) == "string" and params.reason or params.message
  return type(reason) == "string" and label .. " · " .. reason or label
end

---@param err Naive.RpcError?
---@param fallback string
---@return string
local function error_message(err, fallback)
  return type(err) == "table" and type(err.message) == "string" and err.message or fallback
end

---@param rpc Naive.Rpc
---@return Naive.Handlers
local function connect(rpc)
  ---@type table<integer, string>, table<string, integer>, table<integer, Naive.CodexOpening>, table<string, Naive.CodexTurnState>
  local threads, owners, pending, active = {}, {}, {}, {}
  local api = {}

  ---@param ready fun()
  function api.initialize(ready)
    rpc:request("initialize", {
      clientInfo = { name = "naive", title = "Naive", version = worker.version },
    }, function(result, err)
      if err or not result then error(error_message(err, "Failed to start Codex")) end
      rpc:notify("initialized", {})
      ready()
    end)
  end

  ---@param thread string
  ---@param done Naive.HistoryDone
  function api.history(thread, done)
    history(rpc, thread, done)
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
    if not a then return unsupported() end
    if not a.turn then
      -- The server can start streaming before acknowledging turn/start.
      a.early[#a.early + 1] = { p, id, method }
      return
    end
    local run = a.run
    if method == "serverRequest/resolved" then
      local key = worker.json.encode(p.requestId)
      if a.requests[key] then
        a.requests[key] = nil
        run:resolved(key)
      end
      return
    end
    local turn = type(p.turn) == "table" and p.turn or {}
    local incoming = type(p.turnId) == "string" and p.turnId or turn.id
    if incoming ~= a.turn and not (not incoming and method == "mcpServer/elicitation/request") then
      return unsupported()
    end
    if id ~= nil then
      local label = description(method, p)
      if not label then
        unsupported()
        return run:notice("Unsupported request · " .. method)
      end
      local key = worker.json.encode(id)
      if a.requests[key] then return end
      a.requests[key] = { id = id, method = method }
      run:request({
        id = key,
        kind = "approval",
        title = "Approval",
        description = label,
        actions = { { id = "decline", label = "Decline" } },
      })
    elseif method == "item/agentMessage/delta" or method == "item/commandExecution/outputDelta" then
      if type(p.itemId) == "string" and type(p.delta) == "string" then run:delta(p.itemId, p.delta) end
    elseif method == "item/started" or method == "item/completed" then
      local item = p.item
      if type(item) ~= "table" then return end
      if item.type == "commandExecution" then
        local snapshot = command(item)
        if snapshot then run:item(snapshot) end
      elseif item.type == "agentMessage" and type(item.id) == "string" and item.id:find("%S") then
        if method == "item/started" then
          run:item({ id = item.id, kind = "message", status = "running" })
        elseif type(item.text) == "string" then
          run:final(item.id, item.text)
        end
      end
    elseif method == "error" then
      run:notice(error_message(p.error, "Codex error"))
    elseif method == "turn/completed" then
      active[thread] = nil
      if turn.status == "completed" or turn.status == "interrupted" then
        run:finish(turn.status)
      else
        run:finish("failed", error_message(turn.error, "Turn failed"))
      end
    end
  end
  rpc:on("*", notification)

  ---@param run Naive.Run
  function api.interrupt(run)
    local thread = threads[run.session]
    local a = active[thread]
    local opening = pending[run.session]
    if opening and opening.run == run then
      opening.cancelled = true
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
  function api.respond(run, key, action)
    if action ~= "decline" then return end
    local a = active[threads[run.session]]
    local request = a and a.run == run and a.requests[key]
    if not request then return end
    a.requests[key] = nil
    local result = { decision = "decline" }
    if request.method == "item/permissions/requestApproval" then
      result = { permissions = {}, scope = "turn" }
    elseif request.method == "mcpServer/elicitation/request" then
      result = { action = "decline", content = worker.json.null, _meta = worker.json.null }
    end
    rpc:reply(request.id, result)
    run:resolved(key)
  end

  ---@param run Naive.Run
  ---@param thread string
  ---@param text string
  local function start_turn(run, thread, text)
    ---@type Naive.CodexTurnState
    local a = { run = run, early = {}, requests = {} }
    active[thread] = a
    rpc:request("turn/start", {
      threadId = thread, input = { { type = "text", text = text } },
    }, function(result, err)
      local id = type(result) == "table" and type(result.turn) == "table" and result.turn.id
      if type(id) ~= "string" or id == "" then
        active[thread] = nil
        return run:finish("failed", error_message(err, "Codex did not return a turn ID"))
      end
      a.turn = id
      run:started(thread)
      for _, m in ipairs(a.early) do notification(m[1], m[2], m[3]) end
      a.early = nil
      if a.cancelled then api.interrupt(run) end
    end)
  end

  ---@param run Naive.Run
  ---@param text string
  ---@param cwd string
  ---@param native_id? string
  function api.submit(run, text, cwd, native_id)
    local session = run.session
    if threads[session] then return start_turn(run, threads[session], text) end
    local params = {
      cwd = cwd, sandbox = "read-only", approvalPolicy = "on-request", approvalsReviewer = "user",
    }
    if native_id then
      params.threadId, params.excludeTurns = native_id, true
    else
      params.ephemeral = false
    end
    ---@type Naive.CodexOpening
    local opening = { run = run }
    pending[session] = opening
    rpc:request(native_id and "thread/resume" or "thread/start", params, function(result, err)
      pending[session] = nil
      ---@type {id: string, ephemeral?: boolean}?
      local thread = type(result) == "table" and result.thread or nil
      local id = type(thread) == "table" and thread.id
      if not thread or type(id) ~= "string" then
        return run:finish("failed", error_message(err, "Codex did not return a thread ID"))
      end
      if id == "" or thread.ephemeral == true or (native_id and id ~= native_id)
          or (owners[id] and owners[id] ~= session) then
        return run:finish("failed", "Codex did not confirm the requested thread")
      end
      threads[session], owners[id] = id, session
      if opening.cancelled then return run:finish("interrupted") end
      start_turn(run, id, text)
    end)
  end
  return api
end

---@type Naive.Backend
local backend = {
  connect = connect,
  command = { "codex", "app-server", "--stdio" },
  capabilities = { history = true, interrupt = true, respond = true },
  title = require("naive.backends.codex.title"),
}

return backend
