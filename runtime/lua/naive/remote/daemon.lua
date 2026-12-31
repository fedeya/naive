local retry_policy = require("naive.remote.retry")
local store = require("naive.remote.store")

return function(M, shared)
  local delays, permanent = retry_policy.delays, retry_policy.permanent
  local load = store.load
  local save = store.save
  local default_port = shared.default_port
  local options = shared.options
  local transports = shared.transports
  local transport = shared.transport
  local fail = shared.fail
  local guarded = shared.guarded

  ---@type Naive.Process?, boolean
  local process, ready = nil, false
  local waiting = {}
  ---@type string? What to type after `:connect`, once the transport is ready.
  local address

  local authorize, binding
  local function send(message)
    process:write(naive.json.encode(message) .. "\n")
  end

  local function ask(message, reply)
    local result = naive.task.wait(function(done)
      waiting[reply] = waiting[reply] or {}
      table.insert(waiting[reply], done)
      send(message)
    end)
    if not result then
      error("Sharing stopped", 0)
    end
    if result.error then
      error(result.error, 0)
    end
    return result
  end

  local handlers = {}
  function handlers.ready()
    ready = true
  end
  function handlers.pair_request(event)
    local owner = process
    local ok, allowed = pcall(authorize, event.peer)
    if process == owner then
      send { type = "pair_decision", id = event.id, allow = options.auto_pair and ok and allowed == true }
    end
  end
  function handlers.paired(event)
    naive.bridge.emit("naive.remote.paired")
    naive.notify(event.name .. " can now open this Naive", { kind = "success" })
  end
  function handlers.connected(event)
    naive.notify(event.name .. " is connected")
  end

  local function receive(line)
    local event = naive.json.decode(line)
    if type(event) ~= "table" then
      return
    end
    local queue = waiting[event.reply or event.type]
    local done = queue and table.remove(queue, 1)
    if done then
      return done(event)
    end
    if handlers[event.type] then
      handlers[event.type](event)
    end
  end

  local function stop()
    if process then
      process:kill()
    end
    local pending = waiting
    process, ready, waiting, address, authorize, binding = nil, false, {}, nil, nil, nil
    for _, queue in pairs(pending) do
      for _, done in ipairs(queue) do
        done(nil)
      end
    end
  end

  local function listen(port, bind, policy)
    local command = { naive.executable, "remote", "serve", "--port", tostring(port), "--socket", naive.socket }
    if bind then
      table.move({ "--bind", bind }, 1, 2, #command + 1, command)
    end
    authorize = options.auto_pair and policy or nil
    if authorize then
      command[#command + 1] = "--authorize"
    end
    if options.name then
      table.move({ "--name", options.name }, 1, 2, #command + 1, command)
    end
    local problem, started
    started = naive.system(command, {
      cwd = "/",
      stdin = true,
      service = true,
      on_stdout = function(lines)
        for _, line in ipairs(lines) do
          naive.defer(0, function()
            if process == started then
              receive(line)
            end
          end, true)
        end
      end,
      on_stderr = function(lines)
        problem = lines[#lines] or problem
      end,
    }, function(result)
      if process ~= started then
        return
      end
      local running = ready
      problem = result.error or (problem or "exit " .. tostring(result.code)):gsub("^naive: ", "")
      stop()
      if running then
        fail("Sharing stopped · " .. problem)
      end
    end)
    process = started
    for _ = 1, 100 do
      if ready or process ~= started then
        break
      end
      naive.sleep(100)
    end
    if not ready then
      stop()
      if bind and problem and problem:find("Listen ", 1, true) then
        return false
      end
      error(problem or "Sharing did not start", 0)
    end
    binding = bind
    return true
  end

  local function serve(way, port)
    if not naive.executable then
      error("Cannot find the Naive executable", 0)
    end
    if not naive.socket then
      error("Open Naive without --standalone to share it", 0)
    end
    if not process then
      local bind = way.bind and way.bind(port) or nil
      if not listen(port, bind, (bind or not way.bind) and way.authorize) then
        listen(port)
      end
    end
    return binding
  end

  ---@return boolean
  function M.sharing()
    return address ~= nil
  end

  local retry, step = nil, 0
  local function cancel_retry()
    if retry then
      naive.cancel_timer(retry)
      retry = nil
    end
    step = 0
  end

  local function publish(name, port)
    local way = transport(name)
    local bound = serve(way, port)
    local gateway = process
    local result = way.share(port, bound)
    if gateway ~= process then
      error("Sharing stopped", 0)
    end
    local forwarded
    if type(result) == "table" then
      forwarded, result = result.forwarded, result.address
    end
    if type(result) ~= "string" or result == "" then
      error("transport " .. name .. " returned no address", 0)
    end
    save(function(saved)
      saved.sharing = { transport = name, port = port, socket = naive.socket, forwarded = forwarded }
    end)
    address = name .. ":" .. result .. (port == default_port and "" or ":" .. port)
  end

  local function share(name, port)
    if address then
      return
    end
    local ok, reason = pcall(publish, name, port)
    if not ok then
      stop()
      error(reason, 0)
    end
    cancel_retry()
  end

  local function issue()
    local saved = load().sharing
    if saved and saved.socket and saved.socket ~= naive.socket then
      error("Stop sharing the other workspace first", 0)
    end
    if not process then
      local settings = saved and transports[saved.transport] and saved or options
      share(settings.transport, settings.port)
    end
    return { code = ask({ type = "code" }, "code").code, address = address, auto = authorize ~= nil }
  end

  local function unshare()
    cancel_retry()
    stop()
    local saved
    save(function(value)
      if not value.sharing or value.sharing.socket ~= naive.socket then
        return false
      end
      saved, value.sharing = value.sharing, nil
    end)
    local way = saved and transports[saved.transport]
    if way and way.unshare then
      way.unshare(saved.port, saved.forwarded)
    end
  end

  local busy = false
  local function restore()
    local saved = naive.socket and load().sharing
    if not saved or saved.socket ~= naive.socket or address then
      return cancel_retry()
    end
    if not busy then
      busy = true
      local ok, reason = pcall(share, saved.transport, saved.port)
      busy = false
      if ok then
        return
      end
      if step == 0 then
        fail(reason)
      end
      if permanent(reason) then
        return cancel_retry()
      end
    end
    step = math.min(step + 1, #delays)
    local function resume()
      if retry == resume then
        retry = nil
        restore()
      end
    end
    retry = resume
    naive.defer(delays[step], resume, true)
  end

  local function manage(args, peer)
    if naive.bridge.remote(peer) then
      error("Only local clients may manage sharing", 0)
    end
    if args.action == "status" then
      if M.sharing() then
        return true
      end
      local saved = load().sharing
      return (retry or (saved and saved.socket == naive.socket)) and "retrying" or false
    end
    if busy then
      error("Sharing is being updated", 0)
    end
    busy = true
    local ok, value = pcall(function()
      if args.action == "invite" then
        return issue()
      end
      if args.action == "stop" then
        unshare()
        return true
      end
      if not process then
        error("Sharing stopped", 0)
      end
      if args.action == "devices" then
        return ask({ type = "devices" }, "devices").devices
      end
      if args.action == "revoke" then
        assert(type(args.key) == "string")
        ask({ type = "revoke", key = args.key }, "devices")
        local saved = load().sharing
        local way = saved and transports[saved.transport]
        return { hint = options.auto_pair and way and way.revoke_hint or nil }
      end
      error("Unknown sharing action", 0)
    end)
    busy = false
    if not ok then
      error(value, 0)
    end
    return value
  end

  return function()
    local scope = naive.scope("remote", { clear = true, role = "daemon" })
    scope:defer(naive.bridge.handle("naive.remote.share", manage))
    scope:defer(cancel_retry)
    scope:watch(naive.workspace.started, function(started)
      if started then
        scope:spawn(guarded(restore))
      end
    end, { immediate = true, name = "workspace.started", desc = "Keep sharing with paired computers" })
  end
end
