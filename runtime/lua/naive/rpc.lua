local worker = naive --[[@as Naive.Worker]]
-- One dispatcher per connection. The host owns process I/O and deadlines.
---@param send fun(message: Naive.RpcMessage)
---@return Naive.Rpc
---@return fun(message: Naive.RpcMessage)
return function(send)
  ---@type integer, table<Naive.RpcId, Naive.RpcCallback>, table<string, Naive.RpcHandler>
  local next_id, pending, handlers = 0, {}, {}
  local rpc = {}

  local function write(message)
    message.jsonrpc = rpc.jsonrpc
    send(message)
  end

  ---@param method string
  ---@param params table
  ---@param callback Naive.RpcCallback
  function rpc:request(method, params, callback)
    assert(type(callback) == "function", "expected an RPC callback")
    local id = next_id
    next_id = id + 1
    pending[id] = callback
    write({ id = id, method = method, params = params })
  end

  ---@param method string
  ---@param params table
  function rpc:notify(method, params)
    write({ method = method, params = params })
  end

  ---@param id Naive.RpcId
  ---@param result table
  function rpc:reply(id, result)
    write({ id = id, result = result })
  end

  ---@param id Naive.RpcId
  ---@param code integer
  ---@param message string
  function rpc:reject(id, code, message)
    write({ id = id, error = { code = code, message = message } })
  end

  ---@param method string
  ---@param callback Naive.RpcHandler
  function rpc:on(method, callback)
    handlers[method] = callback
  end

  ---@param message Naive.RpcMessage
  local function receive(message)
    if message.method then
      local handle = handlers[message.method] or handlers["*"]
      if handle then
        handle(message.params, message.id, message.method)
      elseif message.id ~= nil then
        rpc:reject(message.id, -32601, "Request unsupported by Naive")
      end
    else
      local callback = pending[message.id]
      if callback then
        pending[message.id] = nil
        local err = message.error
        if err == worker.json.null then err = nil end
        callback(message.result, err)
      end
    end
  end

  return rpc, receive
end
