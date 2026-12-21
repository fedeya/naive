local history = require("naive.backends.codex.history")
local backend = {
  command = { "codex", "app-server", "--stdio" },
  capabilities = { history = true, interrupt = true, respond = true },
  title = require("naive.backends.codex.title"),
}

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

local function error_message(err, fallback)
  return type(err) == "table" and type(err.message) == "string" and err.message or fallback
end

function backend.connect(rpc)
  local threads, owners, pending, active = {}, {}, {}, {}
  local api = {}

  function api.initialize(ready)
    rpc:request("initialize", {
      clientInfo = { name = "naive", title = "Naive", version = naive.version },
    }, function(result, err)
      if err or not result then error(error_message(err, "Failed to start Codex")) end
      rpc:notify("initialized", {})
      ready()
    end)
  end

  function api.history(thread, done)
    history(rpc, thread, done)
  end

  local function notification(p, id, method)
    local function unsupported()
      if id ~= nil then rpc:reject(id, -32601, "Request unsupported by Naive") end
    end
    local thread = type(p) == "table" and p.threadId
    local a = active[thread]
    if not a then return unsupported() end
    if not a.turn then
      -- The server can start streaming before acknowledging turn/start.
      a.early[#a.early + 1] = { p, id, method }
      return
    end
    local run = a.run
    if method == "serverRequest/resolved" then
      local key = naive.json.encode(p.requestId)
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
      local key = naive.json.encode(id)
      if a.requests[key] then return end
      a.requests[key] = { id = id, method = method }
      run:request({
        id = key,
        kind = "approval",
        title = "Approval",
        description = label,
        actions = { { id = "decline", label = "Decline" } },
      })
    elseif method == "item/agentMessage/delta" then
      if type(p.itemId) == "string" and type(p.delta) == "string" then run:delta(p.itemId, p.delta) end
    elseif method == "item/completed" and type(p.item) == "table" and p.item.type == "agentMessage" then
      if type(p.item.id) == "string" and type(p.item.text) == "string" then run:final(p.item.id, p.item.text) end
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
      result = { action = "decline", content = naive.json.null, _meta = naive.json.null }
    end
    rpc:reply(request.id, result)
    run:resolved(key)
  end

  local function start_turn(run, thread, text)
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
    local opening = { run = run }
    pending[session] = opening
    rpc:request(native_id and "thread/resume" or "thread/start", params, function(result, err)
      pending[session] = nil
      local thread = type(result) == "table" and result.thread
      local id = type(thread) == "table" and thread.id
      if type(id) ~= "string" then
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

return backend
