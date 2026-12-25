-- Open the Naive of another computer. A transport decides how to get there.
-- `naive remote` encrypts, pairs and checks permissions, whatever the transport.
local ui = require("naive.ui")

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

local M = {}
local options = { transport = "tailscale", port = 4281, name = nil }
local kinds = { transport = "string", port = "number", name = "string" }
---@type table<string, Naive.RemoteTransport>
local transports = {}

---Add a way to reach other computers. Reusing a name replaces it.
---@param name string
---@param transport Naive.RemoteTransport
function M.register(name, transport)
  assert(type(name) == "string" and name:find("^[%w_-]+$"), "a transport name has letters, digits, _ or -")
  assert(type(transport) == "table", "expected a transport")
  for _, key in ipairs({ "share", "connect" }) do
    assert(type(transport[key]) == "function", "transport " .. name .. " needs " .. key)
  end
  for _, key in ipairs({ "unshare", "hosts" }) do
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
  for key, value in pairs(opts) do options[key] = value end
end

M.register("tailscale", require("naive.remote.tailscale"))

local function transport(name)
  return transports[name] or error("Unknown transport · " .. name, 0)
end

local function fail(reason)
  naive.notify(tostring(reason), { kind = "error" })
end

-- Errors from a transport are for the user, not for a traceback.
local function guarded(action)
  return function(...)
    local ok, reason = pcall(action, ...)
    if not ok then fail(reason) end
  end
end

-- Other workspaces use the same file, so read it before every change.
local function path() return require("naive.paths").data() .. "/remote.json" end

---@return {computers: Naive.RemoteComputer[], sharing?: {transport: string, port: integer}}
local function load()
  local file <close> = io.open(path(), "rb")
  local saved = file and naive.json.decode(file:read("a"))
  saved = type(saved) == "table" and saved or {}
  saved.computers = saved.computers or {}
  return saved
end

local function save(change)
  local saved = load()
  change(saved)
  if #saved.computers == 0 then saved.computers = nil end
  local partial = path() .. ".partial"
  local file = assert(io.open(partial, "wb"))
  local written = file:write(naive.json.encode(saved))
  if not (file:close() and written and os.rename(partial, path())) then error("Cannot save " .. path(), 0) end
end

---Computers that this one is paired with.
function M.computers() return load().computers end

-- Connect ---------------------------------------------------------------------

local function route(computer)
  local value = transport(computer.transport).connect(computer.address, computer.port)
  assert(type(value) == "table" and type(value.command) == "table" and type(value.command[1]) == "string",
    "transport " .. computer.transport .. " must return { command = { ... } }")
  return { command = value.command, env = value.env }
end

---@param computer Naive.RemoteComputer
local function open(computer)
  local target = route(computer)
  target.name, target.key = computer.name, computer.key
  local result = naive.system({ naive.executable, "remote", "attach" }, {
    cwd = "/", foreground = true, env = { NAIVE_REMOTE = naive.json.encode(target) },
  })
  if result.error then fail(result.error) end
end

local function remember(computer)
  save(function(saved)
    local taken = {}
    for i = #saved.computers, 1, -1 do
      local other = saved.computers[i]
      -- Pairing again keeps the name that the user already knows.
      if other.key == computer.key then
        computer.name = other.name
        table.remove(saved.computers, i)
      end
      taken[other.name] = other.key ~= computer.key
    end
    local base, number = computer.name, 2
    while taken[computer.name] do computer.name, number = base .. "-" .. number, number + 1 end
    table.insert(saved.computers, computer)
  end)
end

---@param host {address: string, transport: string, port: integer, label: string}
local function pair(host)
  local code = ui.input("Code that :share shows on " .. naive.str.truncate(host.label, 40))
  if not code or not code:find("%S") then return end
  local invitation = route(host)
  invitation.code, invitation.name = code, options.name
  naive.notify("Pairing with " .. host.label)
  local result = naive.system({ naive.executable, "remote", "pair" }, {
    cwd = "/", stdin = naive.json.encode(invitation), timeout = 30000,
  })
  local paired = result.code == 0 and naive.json.decode(result.stdout)
  if not paired then
    return fail(result.error or result.stderr:match("^naive: (.-)%s*$") or "Could not pair")
  end
  local computer = {
    name = paired.name:gsub("%s+", "-"), key = paired.key,
    transport = host.transport, address = host.address, port = host.port,
  }
  remember(computer)
  open(computer)
end

-- [transport:]address[:port]
local function parse(text)
  local name, rest = text:match("^([%w_-]+):(.+)$")
  if not (name and transports[name]) then name, rest = options.transport, text end
  local address, port = rest:match("^([^:]+):(%d+)$")
  return {
    transport = name, address = address or rest, port = tonumber(port) or options.port, label = address or rest,
  }
end

local function forget(computer)
  save(function(saved)
    for i = #saved.computers, 1, -1 do
      if saved.computers[i].key == computer.key then table.remove(saved.computers, i) end
    end
  end)
  naive.notify("Forgot " .. computer.name .. " · it still allows this computer until you remove it there")
end

local function choose()
  local items, seen = {}, {}
  for _, computer in ipairs(M.computers()) do
    local item = { computer = computer, label = computer.name, detail = computer.transport }
    items[#items + 1] = item
    seen[computer.transport .. ":" .. computer.address] = item
  end
  local problem
  local source = transports[options.transport]
  if source and source.hosts then
    local ok, hosts = pcall(source.hosts)
    if not ok then problem, hosts = hosts, {} end
    table.sort(hosts, function(a, b)
      if a.online ~= b.online then return a.online == true end
      return a.name < b.name
    end)
    for _, host in ipairs(hosts) do
      local known = seen[options.transport .. ":" .. host.address]
      local offline = host.online == false and " · offline" or ""
      if known then
        known.detail = known.detail .. offline
      else
        items[#items + 1] = {
          label = host.name, detail = "not paired" .. offline,
          host = { transport = options.transport, address = host.address, port = options.port, label = host.name },
        }
      end
    end
  end
  if #items == 0 and problem then error(problem, 0) end
  local item = ui.select(items, {
    header = "Connect", action = "connect", empty = "Run :share on the other computer first",
    format_item = function(item) return item.label, item.detail end,
    actions = { { key = "<C-x>", desc = "forget", run = function(item)
      if item.computer then forget(item.computer) else naive.notify("Not paired yet") end
    end } },
  })
  if item and item.computer then return open(item.computer) end
  if item then return pair(item.host) end
end

---Open another computer in this terminal, pairing with it the first time.
---@param text? string Name of a paired computer, or [transport:]address[:port]
M.connect = guarded(function(text)
  if not naive.executable then error("Cannot find the Naive executable", 0) end
  if not text or not text:find("%S") then return choose() end
  text = text:match("^%s*(.-)%s*$")
  for _, computer in ipairs(M.computers()) do
    if computer.name == text then return open(computer) end
  end
  return pair(parse(text))
end)

---@type Naive.CommandComplete
function M.complete(tail)
  local items = {}
  for _, computer in ipairs(M.computers()) do
    if computer.name:sub(1, #tail) == tail then
      items[#items + 1] = {
        label = computer.name, detail = computer.transport, text = "connect " .. computer.name,
        run = function() M.connect(computer.name) end,
      }
    end
  end
  -- A name can also be the start of an address.
  if tail:find("%S") and not (items[1] and items[1].label == tail) then
    items[#items + 1] = {
      label = tail, detail = "Pair with this address", text = "connect " .. tail,
      run = function() M.connect(tail) end,
    }
  end
  return items, "Type the address that :share shows on the other computer"
end

-- Share -----------------------------------------------------------------------

---@type Naive.Process?, boolean
local process, ready = nil, false
local waiting = {}
---@type string? What to type after `:connect`, once the transport is ready.
local address

local function send(message) process:write(naive.json.encode(message) .. "\n") end

-- The process answers in order, so the oldest question of a kind comes first.
local function ask(message, reply)
  return naive.task.wait(function(done)
    waiting[reply] = waiting[reply] or {}
    table.insert(waiting[reply], done)
    send(message)
  end)
end

local dialog
local handlers = {}
function handlers.ready() ready = true end
function handlers.paired(event)
  if dialog and ui.is_open(dialog) then ui.close() end
  naive.notify(event.name .. " can now open this Naive", { kind = "success" })
end
function handlers.connected(event) naive.notify(event.name .. " is connected") end

local function receive(line)
  local event = naive.json.decode(line)
  if type(event) ~= "table" then return end
  local queue = waiting[event.type]
  local done = queue and table.remove(queue, 1)
  if done then return done(event) end
  if handlers[event.type] then handlers[event.type](event) end
end

-- Keep a detached workspace open, so there is something to connect to.
local function stay()
  if process then naive.defer(60000, stay, true) end
end

local function stop()
  if process then process:kill() end
  process, ready, waiting, address = nil, false, {}, nil
end

local function serve(port)
  if process then return end
  if not naive.executable then error("Cannot find the Naive executable", 0) end
  if not naive.socket then error("Open Naive without --standalone to share it", 0) end
  local command = { naive.executable, "remote", "serve", "--port", tostring(port), "--socket", naive.socket }
  if options.name then table.move({ "--name", options.name }, 1, 2, #command + 1, command) end
  local problem, started
  started = naive.system(command, {
    cwd = "/", stdin = true, service = true,
    on_stdout = function(lines)
      for _, line in ipairs(lines) do
        -- Each request to the host needs an action of its own.
        naive.defer(0, function() if process == started then receive(line) end end, true)
      end
    end,
    on_stderr = function(lines) problem = lines[#lines] or problem end,
  }, function(result)
    if process ~= started then return end
    stop()
    fail("Sharing stopped · " .. (result.error or (problem or "exit " .. tostring(result.code)):gsub("^naive: ", "")))
  end)
  process = started
  stay()
  for _ = 1, 100 do
    if ready or process ~= started then break end
    naive.sleep(100)
  end
  if not ready then error("Sharing did not start", 0) end
end

---@return boolean
function M.sharing() return process ~= nil end

-- Asking for another code must not disturb the computers already connected.
local function share(name, port)
  if address then return end
  local way = transport(name)
  serve(port)
  local ok, result = pcall(way.share, port)
  if not ok then error(result, 0) end
  if type(result) ~= "string" then error("transport " .. name .. " returned no address", 0) end
  address = (name == "tailscale" and "" or name .. ":") .. result .. (port == 4281 and "" or ":" .. port)
end

local function invite()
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
    -- Share until told otherwise, also after a restart.
    save(function(saved) saved.sharing = { transport = name, port = port } end)
  end
  local code = ask({ type = "code" }, "code").code
  local function copy(text)
    return function()
      naive.clipboard.write(text)
      naive.notify("Copied")
    end
  end
  dialog = {
    mode = "normal",
    keys = { n = { ["<Esc>"] = ui.close, q = ui.close, y = copy(code), c = copy(":connect " .. address) } },
    render = function(ctx)
      local command = "  :connect " .. address
      local width = math.min(ctx.width, math.max(62, naive.str.width(command) + 4))
      local lines, height = {}, 2
      local function add(text, style, bold)
        lines[#lines + 1] = { ui.span(text, style, bold) }
        height = height + math.max(1, #ui.markdown(text, width - 2), math.ceil(naive.str.width(text) / (width - 2)))
      end
      add("On the other computer, run")
      add("")
      add(command, "accent")
      add("")
      add("and type this code. It works once, for 10 minutes.")
      add("")
      add("  " .. code, "accent", true)
      add("")
      add("That computer will be able to do everything you can do here.", "muted")
      return {
        width = width, height = math.min(height, ctx.height),
        view = ui.frame {
          ui.text(lines, { wrap = true }),
          title = { ui.span(" Connect a computer ", "accent", true) }, style = "line",
          footer = { ui.span(" y copy code  c copy command  Esc close ", "muted") },
        },
      }
    end,
  }
  ui.float(dialog)
end

local function devices()
  local list = ask({ type = "devices" }, "devices").devices
  local device = ui.select(list, {
    header = "Computers that can connect", empty = "No paired computers", action = "remove",
    format_item = function(item)
      return item.name, (item.connected and "connected · " or "") .. "paired " .. os.date("%Y-%m-%d %H:%M", item.paired)
    end,
  })
  if not device then return end
  ask({ type = "revoke", key = device.key }, "devices")
  naive.notify(device.name .. " can no longer connect")
end

local function unshare()
  local saved = load().sharing
  save(function(value) value.sharing = nil end)
  stop()
  local way = saved and transports[saved.transport]
  if way and way.unshare then way.unshare(saved.port) end
  naive.notify("Other computers can no longer connect")
end

M.share = guarded(function()
  if not process then return invite() end
  local choice = ui.select({
    { "Connect a computer", "Show a code", invite },
    { "Paired computers", "See or remove them", devices },
    { "Stop sharing", "Disconnect everybody", unshare },
  }, { header = "Share", action = "choose", format_item = function(item) return item[1], item[2] end })
  if choice then choice[3]() end
end)

-- Come back after a restart. With --standalone there is nothing to share.
naive.group("remote", { clear = true }):on("workspace.start", guarded(function()
  local saved = naive.socket and load().sharing
  -- If the transport fails now, `:share` tries again.
  if saved then share(saved.transport, saved.port) end
end), { desc = "Keep sharing with paired computers" })

return M
