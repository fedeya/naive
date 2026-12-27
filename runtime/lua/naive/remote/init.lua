local ui = naive.ui

---@class Naive.RemoteHost
---@field address string What `connect` needs to reach it.
---@field name string Short name to show.
---@field online? boolean Nil when the transport cannot tell.

---@class Naive.RemoteRoute
---@field command string[] A program whose stdin and stdout lead to the port on the other computer.
---@field env? table<string, string> The place for secrets, because other users can read arguments.

---Functions run in an action, so they can wait for `naive.system`. Raise an
---error with a reason when something fails.
---@class Naive.RemoteTransport
---@field share fun(port: integer): string Make a local port reachable and return the address for `connect`. Runs again every time Naive starts.
---@field connect fun(address: string, port: integer): Naive.RemoteRoute
---@field unshare? fun(port: integer) Undo `share`.
---@field hosts? fun(): Naive.RemoteHost[] Computers to offer in `:connect`.

---@class Naive.RemoteComputer
---@field name string
---@field transport string
---@field address string
---@field port integer
---@field key string Public key that proves its identity.

---@class Naive.Remote
local M = {}
local default_port = 4281
local options = { transport = "tailscale", port = default_port, name = nil }
local kinds = { transport = "string", port = "number", name = "string" }
---@type table<string, Naive.RemoteTransport>
local transports = {}

---Add a way to reach other computers. Reusing a name replaces it.
---@param name string
---@param transport Naive.RemoteTransport
function M.register(name, transport)
  assert(type(name) == "string" and name:find("^[%w_-]+$"), "a transport name has letters, digits, _ or -")
  assert(type(transport) == "table", "expected a transport")
  for _, key in ipairs { "share", "connect" } do
    assert(type(transport[key]) == "function", "transport " .. name .. " needs " .. key)
  end
  for _, key in ipairs { "unshare", "hosts" } do
    assert(transport[key] == nil or type(transport[key]) == "function", key .. " must be a function")
  end
  transports[name] = transport
end

---Change the defaults. Everything works without calling this.
---@param opts {transport?: string, port?: integer, name?: string} The transport for sharing, the local port and what other computers call this one.
function M.setup(opts)
  for key, value in pairs(opts) do
    assert(kinds[key], "unknown remote option: " .. tostring(key))
    assert(type(value) == kinds[key], key .. " must be a " .. kinds[key])
  end
  for key, value in pairs(opts) do
    options[key] = value
  end
end

M.register("tailscale", require("naive.remote.tailscale"))

local function transport(name)
  return transports[name] or error("Unknown transport · " .. name, 0)
end

local function fail(reason)
  naive.notify(tostring(reason), { kind = "error" })
end

local function guarded(action)
  return function(...)
    local ok, reason = pcall(action, ...)
    if not ok then
      fail(reason)
    end
  end
end

local function path()
  return require("naive.paths").data() .. "/remote.json"
end

---A name that tells a computer apart from the others and from this one.
---@param name string
---@param taken table<string, boolean>
---@return string
local function unique(name, taken)
  local base, number = name, 2
  while name == "local" or taken[name] do
    name, number = base .. "-" .. number, number + 1
  end
  return name
end

---@return {computers: Naive.RemoteComputer[], sharing?: {transport: string, port: integer, socket: string}}
local function load()
  local file <close> = io.open(path(), "rb")
  local saved = file and naive.json.decode(file:read("a"))
  saved = type(saved) == "table" and saved or {}
  saved.computers = saved.computers or {}
  local taken = {}
  for _, computer in ipairs(saved.computers) do
    taken[computer.name] = true
  end
  for _, computer in ipairs(saved.computers) do
    if computer.name == "local" then
      computer.name = unique("local", taken)
      taken[computer.name] = true
    end
  end
  return saved
end

local function save(change)
  local lock <close> = assert(naive.fs.lock(path() .. ".lock"))
  local saved = load()
  change(saved)
  if #saved.computers == 0 then
    saved.computers = nil
  end
  local partial = path() .. ".partial"
  local file = assert(io.open(partial, "wb"))
  local written = file:write(naive.json.encode(saved))
  if not (file:close() and written and os.rename(partial, path())) then
    error("Cannot save " .. path(), 0)
  end
end

---Computers that this one is paired with.
function M.computers()
  return load().computers
end

local function route(computer)
  local value = transport(computer.transport).connect(computer.address, computer.port)
  assert(
    type(value) == "table" and type(value.command) == "table" and type(value.command[1]) == "string",
    "transport " .. computer.transport .. " must return { command = { ... } }"
  )
  return { command = value.command, env = value.env }
end

---@param computer Naive.RemoteComputer
local function open(computer)
  local command = { naive.executable }
  for _, arg in ipairs(naive.config_args or {}) do
    table.insert(command, arg)
  end
  table.insert(command, "connect")
  table.insert(command, "--")
  table.insert(command, computer.name)
  local reason
  local result = naive.system(command, {
    cwd = ".",
    foreground = true,
    on_stderr = function(lines)
      for _, line in ipairs(lines) do
        if line:find("%S") then
          reason = line:gsub("^naive: ", "")
        end
      end
    end,
  })
  if result.error or result.code ~= 0 then
    fail(result.error or reason or "Disconnected from " .. computer.name)
  end
end

---The mounted computers by name.
---@return string[]
local function mounted()
  local names = {}
  for _, host in ipairs(naive.hosts.list()) do
    names[#names + 1] = host.name
  end
  return names
end

---@param name string
local function is_mounted(name)
  for _, other in ipairs(mounted()) do
    if other == name then
      return true
    end
  end
  return false
end

---@param name string
---@return Naive.Session[]
local function sessions_on(name)
  local list = {}
  for _, session in ipairs(naive.sessions.list()) do
    if session.host == name then
      list[#list + 1] = session
    end
  end
  return list
end

---Go to the session that was on view last in a mounted computer, or start one.
---@param name string
local function visit(name)
  local best
  for _, session in ipairs(sessions_on(name)) do
    if
      not best
      or session.visited > best.visited
      or (session.visited == best.visited and session.updated_at > best.updated_at)
    then
      best = session
    end
  end
  if best then
    return naive.sessions.focus(best.id)
  end
  require("naive.pickers").new_session(nil, nil, nil, name)
end

---@class Naive.RemoteAttempt
---@field notice table
---@field dialing? boolean The client has the request.
---@field cancelled? boolean

---@type table<string, Naive.RemoteAttempt>
local connecting = {}

---Bring the sessions of a computer into this workspace. The client reports why
---a connection ends, so a failure needs no second notice.
---@param computer Naive.RemoteComputer
local function mount(computer)
  local name = computer.name
  if connecting[name] then
    return naive.notify("Already connecting to " .. name)
  end
  ---@type Naive.RemoteAttempt
  local attempt = { notice = naive.notify("Connecting to " .. name, { kind = "loading" }) }
  connecting[name] = attempt
  local ok, connected = pcall(function()
    local target = route(computer)
    if attempt.cancelled then
      return false
    end
    target.name, target.key = name, computer.key
    return naive.task.wait(function(done)
      naive.hosts.connect(target, done)
      attempt.dialing = true
    end)
  end)
  if connecting[name] == attempt then
    connecting[name] = nil
  end
  attempt.notice:close()
  if attempt.cancelled then
    return
  end
  if not ok then
    error(connected, 0)
  end
  if connected then
    local count = #sessions_on(name)
    local detail = count == 0 and "use :new to start a session there"
      or count .. (count == 1 and " session" or " sessions")
    naive.notify("Connected to " .. name .. " · " .. detail, { kind = "success" })
  end
end

---Only a client of the daemon can hold several computers. A standalone window
---hands its terminal to the other one instead.
---@param computer Naive.RemoteComputer
local function attach(computer)
  if naive.role ~= "client" then
    return open(computer)
  end
  if is_mounted(computer.name) then
    return visit(computer.name)
  end
  return mount(computer)
end

---Take a computer out of the workspace, or stop connecting to it.
---@param name string
local function leave(name)
  local attempt = connecting[name]
  if is_mounted(name) or attempt and attempt.dialing and not attempt.cancelled then
    naive.hosts.disconnect(name)
  end
  if attempt then
    attempt.cancelled = true
    attempt.notice:close()
    if not attempt.dialing then
      connecting[name] = nil
    end
  end
end

---@param name string
local function detach(name)
  leave(name)
  naive.notify((is_mounted(name) and "Disconnected from " or "Stopped connecting to ") .. name)
end

---The computers that `:disconnect` can leave, including those still connecting.
---@return string[]
local function attached()
  local names = mounted()
  for name, attempt in pairs(connecting) do
    if not attempt.cancelled and not is_mounted(name) then
      names[#names + 1] = name
    end
  end
  table.sort(names)
  return names
end

local function remember(computer)
  save(function(saved)
    local taken = {}
    for i = #saved.computers, 1, -1 do
      local other = saved.computers[i]
      if other.key == computer.key then
        computer.name = other.name
        table.remove(saved.computers, i)
      end
      taken[other.name] = other.key ~= computer.key
    end
    computer.name = unique(computer.name, taken)
    table.insert(saved.computers, computer)
  end)
end

---@param host {address: string, transport: string, port: integer, label: string}
local function enroll(host, code)
  local invitation = route(host)
  invitation.code, invitation.name = code, options.name
  local result = naive.system({ naive.executable, "remote", "pair" }, {
    cwd = "/",
    stdin = naive.json.encode(invitation),
    timeout = 30000,
  })
  local paired = result.code == 0 and naive.json.decode(result.stdout)
  if not paired then
    error(result.error or result.stderr:match("^naive: (.-)%s*$") or "Could not pair", 0)
  end
  local computer = {
    name = paired.name:gsub("%s+", "-"),
    key = paired.key,
    transport = host.transport,
    address = host.address,
    port = host.port,
  }
  remember(computer)
  return computer
end

local function pair(host)
  local code = ui.input("Code that :share shows on " .. naive.str.truncate(host.label, 40))
  if code and code:find("%S") then
    attach(enroll(host, code))
  end
end

local function parse(text)
  local name, rest = text:match("^([%w_-]+):(.+)$")
  if not (name and transports[name]) then
    name, rest = options.transport, text
  end
  local address, port = rest:match("^([^:]+):(%d+)$")
  return {
    transport = name,
    address = address or rest,
    port = tonumber(port) or default_port,
    label = address or rest,
  }
end

local function known(text)
  local host = parse(text)
  local computers = M.computers()
  for _, computer in ipairs(computers) do
    if computer.name == text then
      return computer
    end
  end
  for _, computer in ipairs(computers) do
    if computer.transport == host.transport and computer.address == host.address and computer.port == host.port then
      return computer
    end
  end
end

function M.resolve(input)
  local ok, result = pcall(function()
    local args = naive.json.decode(input)
    local computer = known(args.host)
    if not computer then
      if type(args.code) ~= "string" then
        return { prompt = true }
      end
      computer = enroll(parse(args.host), args.code)
    end
    local target = route(computer)
    target.name, target.key = computer.name, computer.key
    return target
  end)
  return naive.json.encode(ok and result or { error = tostring(result) })
end

local function forget(computer)
  save(function(saved)
    for i = #saved.computers, 1, -1 do
      if saved.computers[i].key == computer.key then
        table.remove(saved.computers, i)
      end
    end
  end)
  leave(computer.name)
  naive.notify("Forgot " .. computer.name .. " · it still allows this computer until you remove it there")
end

local function choose()
  local items, seen = {}, {}
  for _, computer in ipairs(M.computers()) do
    local item = { computer = computer, label = computer.name, detail = computer.transport }
    if is_mounted(computer.name) then
      item.mounted, item.detail = true, "mounted · " .. item.detail
    end
    items[#items + 1] = item
    seen[computer.transport .. ":" .. computer.address] = item
  end
  local problem
  local source = transports[options.transport]
  if source and source.hosts then
    local ok, hosts = pcall(source.hosts)
    if not ok then
      problem, hosts = hosts, {}
    end
    table.sort(hosts, function(a, b)
      if a.online ~= b.online then
        return a.online == true
      end
      return a.name < b.name
    end)
    for _, host in ipairs(hosts) do
      local known = seen[options.transport .. ":" .. host.address]
      local offline = host.online == false and " · offline" or ""
      if known then
        known.detail = known.detail .. (known.mounted and "" or offline)
      else
        items[#items + 1] = {
          label = host.name,
          detail = "not paired" .. offline,
          host = { transport = options.transport, address = host.address, port = default_port, label = host.name },
        }
      end
    end
  end
  if #items == 0 and problem then
    error(problem, 0)
  end
  local item = ui.select(items, {
    preset = "dropdown",
    header = "Connect",
    action = "connect",
    empty = "Run :share on the other computer first",
    format_item = function(item)
      return item.label, item.detail, item.mounted
    end,
    actions = {
      {
        key = "<C-d>",
        desc = "disconnect",
        run = function(item)
          if item.mounted then
            detach(item.label)
          else
            naive.notify("Not connected to " .. item.label)
          end
        end,
      },
      {
        key = "<C-x>",
        desc = "forget",
        run = function(item)
          if item.computer then
            forget(item.computer)
          else
            naive.notify("Not paired yet")
          end
        end,
      },
    },
  })
  if item and item.computer then
    return attach(item.computer)
  end
  if item then
    return pair(item.host)
  end
end

---Show the sessions of another computer next to yours, pairing with it the first
---time. For a connected one, go to its last session. A standalone window opens
---the other computer in this terminal instead.
---@param text? string Name of a paired computer, or [transport:]address[:port]
M.connect = guarded(function(text)
  if not naive.executable then
    error("Cannot find the Naive executable", 0)
  end
  if naive.host.remote then
    error("Return to your local workspace to connect", 0)
  end
  if not text or not text:find("%S") then
    return choose()
  end
  text = text:match("^%s*(.-)%s*$")
  local computer = known(text)
  if computer then
    return attach(computer)
  end
  return pair(parse(text))
end)

---Take the sessions of another computer out of this workspace. They keep running there.
---@param text? string Name of a connected computer. Without it, the only one, or a choice.
M.disconnect = guarded(function(text)
  local name = text and text:match("^%s*(.-)%s*$") or ""
  local names = attached()
  if name ~= "" then
    for _, other in ipairs(names) do
      if other == name then
        return detach(name)
      end
    end
    error("Not connected to " .. name, 0)
  end
  if #names == 0 then
    return naive.notify("No other computer is connected")
  end
  local choice = names[1]
  if names[2] then
    choice = ui.select(names, { preset = "select", header = "Disconnect", action = "disconnect" })
  end
  if choice then
    detach(choice)
  end
end)

---@type Naive.CommandComplete
function M.complete(tail)
  local items = {}
  for _, computer in ipairs(M.computers()) do
    if computer.name:sub(1, #tail) == tail then
      items[#items + 1] = {
        label = computer.name,
        detail = (is_mounted(computer.name) and "mounted · " or "") .. computer.transport,
        text = "connect " .. computer.name,
        run = function()
          M.connect(computer.name)
        end,
      }
    end
  end
  if tail:find("%S") and not (items[1] and items[1].label == tail) then
    items[#items + 1] = {
      label = tail,
      detail = "Pair with this address",
      text = "connect " .. tail,
      run = function()
        M.connect(tail)
      end,
    }
  end
  return items, "Type the address that :share shows on the other computer"
end

---@type Naive.CommandComplete
function M.complete_disconnect(tail)
  local items = {}
  for _, name in ipairs(attached()) do
    if name:sub(1, #tail) == tail then
      items[#items + 1] = {
        label = name,
        text = "disconnect " .. name,
        run = function()
          M.disconnect(name)
        end,
      }
    end
  end
  return items, "No other computer is connected"
end

---@type Naive.Process?, boolean
local process, ready = nil, false
local waiting = {}
---@type string? What to type after `:connect`, once the transport is ready.
local address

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

local dialog
local handlers = {}
function handlers.ready()
  ready = true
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
  process, ready, waiting, address = nil, false, {}, nil
  for _, queue in pairs(pending) do
    for _, done in ipairs(queue) do
      done(nil)
    end
  end
end

local function serve(port)
  if process then
    return
  end
  if not naive.executable then
    error("Cannot find the Naive executable", 0)
  end
  if not naive.socket then
    error("Open Naive without --standalone to share it", 0)
  end
  local command = { naive.executable, "remote", "serve", "--port", tostring(port), "--socket", naive.socket }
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
    stop()
    fail("Sharing stopped · " .. (result.error or (problem or "exit " .. tostring(result.code)):gsub("^naive: ", "")))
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
    error("Sharing did not start", 0)
  end
end

---@return boolean
function M.sharing()
  return process ~= nil
end

local function share(name, port)
  if address then
    return
  end
  local way = transport(name)
  serve(port)
  local ok, result = pcall(way.share, port)
  if not ok then
    error(result, 0)
  end
  if type(result) ~= "string" then
    error("transport " .. name .. " returned no address", 0)
  end
  address = name .. ":" .. result .. (port == default_port and "" or ":" .. port)
end

local function issue()
  local saved = load().sharing
  if saved and saved.socket and saved.socket ~= naive.socket then
    error("Stop sharing the other workspace first", 0)
  end
  if process then
    local sharing = load().sharing or options
    share(sharing.transport, sharing.port)
  else
    local name, port = options.transport, options.port
    local ok, reason = pcall(share, name, port)
    if not ok then
      stop()
      error(reason, 0)
    end
    save(function(saved)
      saved.sharing = { transport = name, port = port, socket = naive.socket }
    end)
  end
  return { code = ask({ type = "code" }, "code").code, address = address }
end

local function call(action, key)
  local result, reason = naive.bridge.call("naive.remote.share", { action = action, key = key })
  if reason then
    error(reason, 0)
  end
  return result
end

local function invite()
  local invitation = call("invite")
  local code, address = invitation.code, invitation.address
  local function copy(text)
    return function()
      naive.clipboard.write(text)
      naive.notify("Copied")
    end
  end
  local offset, last = 0, 0
  local function scroll(step)
    offset = math.max(0, math.min(last, offset + step))
  end
  local function down()
    scroll(1)
  end
  local function up()
    scroll(-1)
  end
  dialog = {
    mode = "normal",
    keys = {
      n = {
        ["<Esc>"] = ui.close,
        q = ui.close,
        y = copy(code),
        c = copy(":connect " .. address),
        j = down,
        k = up,
        ["<Down>"] = down,
        ["<Up>"] = up,
      },
    },
    render = function(ctx)
      local command = "  :connect " .. address
      local width = math.min(ctx.width, math.max(64, naive.str.width(command) + 4))
      local columns = math.max(1, width - 4)
      local function contents(spaced)
        local lines, rows = {}, 0
        for _, line in ipairs {
          { "On the other computer, run" },
          { command, "accent" },
          { "and type this code. It works once, for 10 minutes." },
          { "  " .. code, "accent", true },
          { "That computer will be able to do everything you can do here.", "muted" },
        } do
          if spaced and rows > 0 then
            lines[#lines + 1], rows = "", rows + 1
          end
          lines[#lines + 1] = { ui.span(table.unpack(line)) }
          rows = rows + math.max(1, #ui.markdown(line[1], columns), math.ceil(naive.str.width(line[1]) / columns))
        end
        return lines, rows
      end
      local lines, rows = contents(true)
      if rows + 2 > ctx.height then
        lines, rows = contents(false)
      end
      local hints = { { "y", "copy code" }, { "c", "copy command" }, { "Esc", "close" } }
      if rows + 2 > ctx.height then
        table.insert(hints, 1, { "j/k", "scroll" })
      end
      local view = ui.card.float(ctx, {
        ui.text(lines, { wrap = true, offset = math.min(offset, last), on_scroll = scroll }),
        width = width,
        rows = rows,
        inset = true,
        title = "Connect a computer",
        hints = hints,
      })
      last = math.max(0, rows - view.rows)
      return view
    end,
  }
  ui.float(dialog)
end

local function devices()
  local list = call("devices")
  local device = ui.select(list, {
    preset = "dropdown",
    header = "Computers that can connect",
    empty = "No paired computers",
    action = "remove",
    format_item = function(item)
      return item.name,
        (item.connected and "connected · " or "") .. "paired " .. os.date("%Y-%m-%d %H:%M", item.paired)
    end,
  })
  if not device then
    return
  end
  if
    ui.select(
      { "Cancel", "Remove access" },
      { preset = "select", header = "Remove " .. device.name .. "?", action = "confirm" }
    ) ~= "Remove access"
  then
    return
  end
  call("revoke", device.key)
  naive.notify(device.name .. " can no longer connect")
end

local function unshare()
  local saved = load().sharing
  save(function(value)
    value.sharing = nil
  end)
  stop()
  local way = saved and transports[saved.transport]
  if way and way.unshare then
    way.unshare(saved.port)
  end
end

local busy = false
local function manage(args, peer)
  if naive.bridge.remote(peer) then
    error("Only local clients may manage sharing", 0)
  end
  if args.action == "status" then
    return M.sharing()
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
      return true
    end
    error("Unknown sharing action", 0)
  end)
  busy = false
  if not ok then
    error(value, 0)
  end
  return value
end

local function disconnect_everybody()
  call("stop")
  naive.notify("Other computers can no longer connect")
end

M.share = guarded(function()
  if naive.host.remote then
    error("Sharing is only available on the local computer", 0)
  end
  if not call("status") then
    return invite()
  end
  local choice = ui.select({
    { "Connect a computer", "Show a code", invite },
    { "Paired computers", "See or remove them", devices },
    { "Stop sharing", "Disconnect everybody", disconnect_everybody },
  }, {
    preset = "select",
    header = "Share",
    action = "choose",
    format_item = function(item)
      return item[1], item[2]
    end,
  })
  if choice then
    choice[3]()
  end
end)

if naive.role ~= "client" then
  naive.bridge.handle("naive.remote.share", manage)
  naive.group("remote", { clear = true, role = "daemon" }):on(
    "workspace.start",
    guarded(function()
      local saved = naive.socket and load().sharing
      if saved and saved.socket == naive.socket then
        busy = true
        local ok, reason = pcall(share, saved.transport, saved.port)
        busy = false
        if not ok then
          error(reason, 0)
        end
      end
    end),
    { desc = "Keep sharing with paired computers" }
  )
end
if naive.role ~= "daemon" then
  naive.bridge.on("naive.remote.paired", function()
    if dialog and ui.is_open(dialog) then
      ui.close()
    end
    dialog = nil
  end)
end

return M
