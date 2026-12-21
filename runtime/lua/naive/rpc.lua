-- One dispatcher per connection. The host owns process I/O and deadlines.
return function(send)
  local next_id, pending, handlers = 0, {}, {}
  local rpc = {}

  function rpc:request(method, params, callback)
    assert(type(callback) == "function", "expected an RPC callback")
    local id = next_id
    next_id = id + 1
    pending[id] = callback
    send({ id = id, method = method, params = params })
  end

  function rpc:notify(method, params)
    send({ method = method, params = params })
  end

  function rpc:reply(id, result)
    send({ id = id, result = result })
  end

  function rpc:reject(id, code, message)
    send({ id = id, error = { code = code, message = message } })
  end

  function rpc:on(method, callback)
    handlers[method] = callback
  end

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
        if err == naive.json.null then err = nil end
        callback(message.result, err)
      end
    end
  end

  return rpc, receive
end
