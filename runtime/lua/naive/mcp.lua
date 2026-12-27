---Named MCP servers that Naive hands to the agent of each session.
---@class Naive.Mcp
local M = {}
---@type {name: string, source: Naive.McpServer|fun(ctx: Naive.AgentContext): Naive.McpServer?}[]
local entries = {}
local fields =
  { command = true, args = true, env = true, url = true, headers = true, relay = true, oauth = true, revision = true }
local oauth = require("naive.oauth")

---What a relay passes to carry MCP over streamable HTTP. Change it before
---the first conversation to let another header through.
---@type {methods: string[], forward: string[], claim: string[], max_bytes: integer, timeout: integer}
M.transport = {
  methods = { "GET", "POST", "DELETE" },
  forward = { "accept", "content-type", "last-event-id", "mcp-*" },
  claim = { "mcp-session-id" },
  max_bytes = 8 * 1024 * 1024,
  timeout = 60 * 60 * 1000,
}

---@class Naive.McpRoute
---@field url string The address of the server that it was opened for.
---@field relay Naive.Relay
---@field last? Naive.McpStatus
---@field spec Naive.McpServer
---@field account? Naive.OAuthAccount
---@field challenge? string
---@field step_up? boolean
---@field usable? boolean
---@field connected? boolean A POST succeeded on this connection.
---@field revision? integer
---@field retry_at? integer
---@field retry_delay? integer

---@type table<integer, table<string, Naive.McpRoute>>
local routes = {}
---@type table<Naive.OAuthAccount, {unwatch: fun(), refusals: integer}>
local signed = {}

local function stop_unused()
  local used = {}
  for _, open in pairs(routes) do
    for _, route in pairs(open) do
      if route.account and not route.relay.closed then
        used[route.account] = true
      end
    end
  end
  for account, track in pairs(signed) do
    if not used[account] then
      track.unwatch()
      signed[account] = nil
    end
  end
end

local function remove_account(name)
  for session, open in pairs(routes) do
    local route = open[name]
    if route and route.account then
      route.relay:close()
      open[name] = nil
      if not next(open) then
        routes[session] = nil
      end
    end
  end
  stop_unused()
end

---Copy only what an adapter may read. Empty lists stay out so they never
---reach a provider as the wrong JSON type.
---@param name string
---@param spec Naive.McpServer
---@return Naive.McpServer
local function check(name, spec)
  local function expect(ok, problem)
    if not ok then
      error(("MCP server %s · %s"):format(name, problem), 0)
    end
  end
  expect(type(spec) == "table", "expected a table with command or url")
  for key in pairs(spec) do
    expect(fields[key], "unknown field " .. tostring(key))
  end
  local function map(field)
    expect(spec[field] == nil or type(spec[field]) == "table", field .. " must map names to text")
    local values
    for key, value in pairs(spec[field] or {}) do
      expect(type(key) == "string" and key ~= "" and type(value) == "string", field .. " must map names to text")
      values = values or {}
      values[key] = value
    end
    return values
  end
  expect(spec.revision == nil or type(spec.revision) == "string", "revision must be text")
  if spec.url ~= nil then
    expect(type(spec.url) == "string" and spec.url:match("^https?://%S+$"), "url must start with http:// or https://")
    expect(spec.command == nil and spec.args == nil and spec.env == nil, "set either url or command")
    expect(spec.relay == nil or type(spec.relay) == "boolean", "relay must be true or false")
    local headers, relay, sign = map("headers"), spec.relay, spec.oauth
    expect(sign == nil or type(sign) == "boolean" or type(sign) == "table", "oauth must be true or a table")
    if sign then
      expect(relay ~= false, "oauth needs the relay")
      for header in pairs(headers or {}) do
        expect(header:lower() ~= "authorization", "oauth sets Authorization, so leave it out of headers")
      end
      local opts = { name = name, resource = spec.url }
      for key, value in pairs(sign == true and {} or sign) do
        expect(
          key == "resource"
            or key == "client_id"
            or key == "client_secret"
            or key == "issuer"
            or key == "scopes"
            or key == "port",
          "unknown field oauth." .. tostring(key)
        )
        if key == "resource" then
          opts.url = spec.url
        end
        opts[key] = value
      end
      local ok, problem = pcall(oauth.check, opts)
      expect(ok, "oauth · " .. tostring(problem):gsub("^.-:%d+: ", ""))
      return { url = spec.url, headers = headers, relay = true, oauth = opts, revision = spec.revision }
    end
    if relay == nil then
      relay = headers ~= nil
    end
    return { url = spec.url, headers = headers, relay = relay or nil, revision = spec.revision }
  end
  expect(type(spec.command) == "string" and spec.command ~= "", "set command or url")
  expect(spec.headers == nil, "headers need a url")
  expect(spec.relay == nil, "relay needs a url")
  expect(spec.oauth == nil, "oauth needs a url")
  expect(spec.args == nil or type(spec.args) == "table", "args must be a list of text")
  local args, count, last = nil, 0, 0
  for key, value in pairs(spec.args or {}) do
    expect(math.type(key) == "integer" and key >= 1 and type(value) == "string", "args must be a list of text")
    args = args or {}
    args[key], count, last = value, count + 1, math.max(last, key)
  end
  expect(count == last, "args must be a list of text")
  return { command = spec.command, args = args, env = map("env"), revision = spec.revision }
end

---@param name string
---@param source Naive.McpServer|fun(ctx: Naive.AgentContext): Naive.McpServer?
function M.add(name, source)
  assert(
    type(name) == "string" and #name <= 64 and name:match("^[%w_-]+$"),
    "expected a server name of letters, digits, _ or -"
  )
  assert(name ~= "naive", "naive is the name of the built-in server")
  assert(not name:find("__", 1, true), "expected a server name without __, which separates it from its tools")
  assert(not name:find("^_") and not name:find("_$"), "expected a server name that does not start or end with _")
  assert(not name:find("^naive_"), "naive_ is the prefix of the built-in server")
  if type(source) ~= "function" then
    check(name, source)
  end
  for _, entry in ipairs(entries) do
    if entry.name == name then
      entry.source = source
      return
    end
  end
  entries[#entries + 1] = { name = name, source = source }
end

function M.remove(name)
  for i, entry in ipairs(entries) do
    if entry.name == name then
      remove_account(name)
      return table.remove(entries, i)
    end
  end
end

function M.clear()
  for _, entry in ipairs(entries) do
    remove_account(entry.name)
  end
  entries = {}
end

function M.list()
  local names = {}
  for i, entry in ipairs(entries) do
    names[i] = entry.name
  end
  return names
end

---Read every server as it is registered now. A function can add and remove
---servers, which counts from the next call on.
---@param ctx Naive.AgentContext
---@return string[] names In the order of the list, also of the ones without a server.
---@return table<string, Naive.McpServer> servers
---@return table<string, true> failed
---@return any problem The first one.
local function read(ctx)
  local snapshot, names, servers, failed, problem = {}, {}, {}, {}, nil
  for i, entry in ipairs(entries) do
    snapshot[i], names[i] = { name = entry.name, source = entry.source }, entry.name
  end
  for _, entry in ipairs(snapshot) do
    local ok, spec = pcall(function()
      local spec = entry.source
      if type(spec) == "function" then
        spec = spec(ctx)
      end
      return spec and check(entry.name, spec) or nil
    end)
    if ok then
      servers[entry.name] = spec
    else
      failed[entry.name] = true
      problem = problem or spec or "unknown error"
    end
  end
  return names, servers, failed, problem
end

---The servers of a session as you wrote them. `relay` is true for the ones
---that go through Naive. This opens nothing, so inspectors can call it.
---@param ctx Naive.AgentContext
---@return table<string, Naive.McpServer>? servers Nil when the session gets none.
function M.resolve(ctx)
  local _, servers, _, problem = read(ctx)
  if problem then
    error(problem, 0)
  end
  return next(servers) and servers or nil
end

local group = naive.group("mcp", { clear = true, role = "daemon" })
group:on("session.signal", function(event)
  local data = event.data
  if data.kind ~= "mcp_connect" then
    return
  end
  local route = (routes[event.session.id] or {})[data.name]
  if route then
    route.connected = nil
  end
end)

local snapshots = {}
local function take(ctx)
  local snapshot = snapshots[ctx.session]
  if not snapshot then
    return read(ctx)
  end
  snapshots[ctx.session] = nil
  return table.unpack(snapshot, 1, snapshot.n)
end

group:on("session.before_submit", function(event)
  snapshots[event.session.id] = nil
  if #entries == 0 then
    return
  end
  local snapshot = table.pack(read(naive.tools.inspect(event.session)))
  local servers = snapshot[2]
  local tasks = {}
  for _, spec in pairs(servers) do
    if spec.oauth then
      local account = oauth.account(spec.oauth)
      account:reload()
      local status = account:status()
      if status.retrying and status.state ~= "signing_in" and (status.retry_at or 0) <= oauth.now() then
        local _, task = account:refresh()
        if task then
          tasks[#tasks + 1] = task
        end
      end
    end
  end
  if #tasks > 0 then
    naive.task.race {
      function()
        for _, task in ipairs(tasks) do
          task:join()
        end
      end,
      function()
        naive.sleep(5000)
      end,
    }
  end
  snapshots[event.session.id] = snapshot
end, { desc = "Renew expired MCP sign-ins before the agent connects" })

---What one answer says about a server. Replace it to word or weigh answers
---differently.
---@param result Naive.RelayResult
---@return boolean? ok, string? problem, string? hint Nothing for an answer that says nothing.
function M.judge(result)
  local status = result.status
  if not status then
    local error = result.error or "unknown error"
    return false, "not reachable", error:match(".* · (.*)$") or error
  end
  if status < 300 or status == 304 then
    return true
  end
  if status == 401 or status == 403 then
    return false, ("credentials refused (%d)"):format(status), "check its headers"
  end
  if status < 400 then
    return false, ("redirected (%d)"):format(status), "check its url"
  end
  if status >= 500 then
    return false, ("server failed (%d)"):format(status)
  end
  if result.method ~= "POST" then
    return nil
  end
  if status == 404 then
    return false, "not found (404)", "check its url"
  end
  return false, ("request refused (%d)"):format(status)
end

---What the agent reads when the server of a sign-in answers 401. Replace it
---to word it differently.
---@param name string
---@param signed_in boolean Naive has a token or a grant to renew it.
---@param pending? boolean A browser sign-in is in progress.
---@return string
function M.hint(name, signed_in, pending)
  if pending then
    return ("Finish signing in to %s in the browser, then try on the next turn."):format(name)
  end
  if signed_in then
    return (
      "Naive is renewing its sign-in to the MCP server %s. Try again in a moment. "
      .. "If it keeps failing, ask the user to type :mcp in Naive and sign in to %s again."
    ):format(name, name)
  end
  return (
    "The MCP server %s needs a sign-in. Ask the user to type :mcp in Naive, select %s "
    .. "and press Ctrl-s. The tools return on the next turn after sign-in."
  ):format(name, name)
end

---@param name string
---@param spec Naive.McpServer
---@param session integer
---@return Naive.RelayOptions
local function request(name, spec, session)
  local options = { url = spec.url, headers = spec.headers, session = session }
  for key, value in pairs(M.transport) do
    options[key] = value
  end
  local account = spec.oauth and oauth.account(spec.oauth)
  if account then
    local token = account:token()
    options.headers = {}
    for header, value in pairs(spec.headers or {}) do
      options.headers[header] = value
    end
    if token then
      options.headers.Authorization = "Bearer " .. token
    end
    options.report = { "www-authenticate" }
    local status = account:status()
    options.replace = { [401] = M.hint(name, token ~= nil or status.retrying == true, status.state == "signing_in") }
  end
  return options
end

---@param name string
---@param spec Naive.McpServer
---@param ctx Naive.AgentContext
---@return Naive.McpRoute
local function connect(name, spec, ctx)
  ---@type Naive.McpRoute
  local route = { url = spec.url }
  local options = request(name, spec, ctx.session)
  local function backoff()
    if route.usable and not route.retry_at then
      route.retry_delay = route.retry_delay and math.min(route.retry_delay * 2, 600) or 30
      route.retry_at = oauth.now() + route.retry_delay
    end
  end
  options.on_result = function(result)
    local refused = result.status == 401 or result.status == 403
    if route.relay.closed or (refused and result.generation and result.generation ~= route.relay.generation) then
      return
    end
    local account = route.account
    local initializing = account and result.method == "POST" and not route.connected
    if result.cancelled then
      if initializing then
        backoff()
      end
      return
    end
    if result.missed then
      route.last = nil
    end
    local ok, problem, hint = M.judge(result)
    local asked = account and result.headers and result.headers["www-authenticate"]
    local step_up = result.status == 403 and asked and oauth.challenge(asked).error == "insufficient_scope"
    if step_up then
      route.step_up, route.challenge = true, asked
    elseif asked and not route.step_up and refused then
      route.challenge = asked
    end
    if account and result.status == 401 then
      route.retry_at = nil
    end
    if initializing and ok == false then
      if result.status == 401 then
        route.usable = false
      else
        backoff()
      end
    end
    if account and refused then
      ok, problem, hint = M.refused(account, result)
    elseif account and ok and signed[account] then
      if result.method == "POST" then
        route.connected = true
        route.retry_at, route.retry_delay = nil, nil
      end
      signed[account].refusals = 0
    end
    if ok ~= nil and (not route.step_up or step_up) then
      route.last = { ok = ok, problem = problem, hint = hint, at = os.time() }
    end
  end
  options.on_close = function()
    local open = routes[ctx.session]
    if open and open[name] == route then
      open[name] = nil
    end
    if open and not next(open) then
      routes[ctx.session] = nil
    end
    stop_unused()
  end
  local relay, reason = naive.net.relay(options)
  if not relay then
    error(("MCP server %s · could not open its relay · %s"):format(name, reason), 0)
  end
  route.relay = relay
  return route
end

---What to do when a server refuses the token of an account. Replace it to
---renew or give up under other rules.
---@param account Naive.OAuthAccount
---@param result Naive.RelayResult
---@return boolean? ok, string? problem, string? hint
function M.refused(account, result)
  local asked = oauth.challenge(result.headers and result.headers["www-authenticate"])
  if result.status == 403 then
    if asked.error ~= "insufficient_scope" then
      return false, "access refused (403)"
    end
    return false, "more access needed", "sign in again to grant it"
  end
  local status, track = account:status(), signed[account]
  if status.state == "signing_in" then
    return false, "signing in"
  end
  if status.retrying then
    return false, "retrying"
  end
  if status.state ~= "signed_in" then
    return false, "sign in needed"
  end
  if status.renewing then
    account:refresh(true)
    return nil
  end
  track.refusals = track.refusals + 1
  if track.refusals > 2 then
    account:forget("the server refused the tokens of its own sign-in")
  elseif not account:refresh(true) then
    account:forget("the sign-in ended · sign in again")
  end
  return nil
end

local function availability(route, account, event)
  local usable = account:token() ~= nil
  if event == "signed_in" then
    route.connected, route.retry_at, route.retry_delay = nil, nil, nil
  end
  local retry = route.retry_at and oauth.now() >= route.retry_at
  local restored = route.usable == false and not route.connected and not route.retry_at
  if usable and (event == "signed_in" or restored or retry) then
    route.revision = (route.revision or 0) + 1
    route.retry_at = nil
  end
  route.usable = usable
end

---@param account Naive.OAuthAccount
local function follow(account)
  if signed[account] then
    return
  end
  local track = { refusals = 0 }
  track.unwatch = account:watch(function(event)
    local status = account:status()
    if event == "signed_in" then
      track.refusals = 0
    end
    for session, open in pairs(routes) do
      for server, route in pairs(open) do
        if route.account == account then
          if not route.relay:set(request(server, route.spec, session)) then
            route.relay:close()
          end
          availability(route, account, event)
          if event == "signed_in" then
            route.step_up = nil
          end
          if not route.step_up and status.state == "signed_in" and not status.problem then
            route.last, route.challenge = nil, nil
          end
        end
      end
    end
    stop_unused()
  end)
  signed[account] = track
end

---@param session integer
---@param name string
local function close(session, name)
  local open = routes[session]
  local route = open[name]
  open[name] = nil
  if not next(open) then
    routes[session] = nil
  end
  route.relay:close()
  stop_unused()
end

---A server that cannot be read now was not removed. Another address is another
---server, which has to receive neither the token nor the MCP sessions.
---@param session integer
---@param servers table<string, Naive.McpServer>
---@param failed table<string, true>
local function close_removed(session, servers, failed)
  for name, route in pairs(routes[session] or {}) do
    local spec = servers[name]
    if not failed[name] and not (spec and spec.relay and spec.url == route.url) then
      close(session, name)
    end
  end
end

---Close the relays that a session no longer uses and open none. For a turn
---that cannot start, so that a removed server does not stay reachable.
---@param ctx Naive.AgentContext
function M.prune(ctx)
  local _, servers, failed = take(ctx)
  close_removed(ctx.session, servers, failed)
end

---What the provider of a session receives. A relayed server keeps its name
---and points at Naive, which holds the real address and headers. The local
---address and its credential stay the same until the session loses the server
---or the server gets another `url`.
---@param ctx Naive.AgentContext
---@return table<string, Naive.McpServer>? servers
function M.prepare(ctx)
  local names, servers, failed, problem = take(ctx)
  local session, opened = ctx.session, {}
  close_removed(session, servers, failed)
  if problem then
    error(problem, 0)
  end
  ---@param name string
  ---@param spec Naive.McpServer
  ---@return Naive.McpServer
  local function entry(name, spec)
    local account = spec.oauth and oauth.account(spec.oauth)
    if account then
      account:reload()
    end
    local route = (routes[session] or {})[name]
    if not route or not route.relay:set(request(name, spec, session)) then
      local fresh = connect(name, spec, ctx)
      if route then
        close(session, name)
      end
      route = fresh
      routes[session] = routes[session] or {}
      routes[session][name] = route
      opened[#opened + 1] = name
    end
    route.spec, route.account = spec, account
    local revision = spec.revision
    if account then
      follow(account)
      availability(route, account)
      revision = (revision or "") .. "/" .. (route.revision or 0)
    end
    return { url = route.relay.url, headers = { Authorization = "Bearer " .. route.relay.token }, revision = revision }
  end
  local result = {}
  local ok, reason = pcall(function()
    for _, name in ipairs(names) do
      local spec = servers[name]
      if spec and spec.relay then
        result[name] = entry(name, spec)
      else
        result[name] = spec
      end
    end
  end)
  stop_unused()
  if not ok then
    for _, name in ipairs(opened) do
      close(session, name)
    end
    error(reason, 0)
  end
  return next(result) and result or nil
end

---What the relayed servers of a session last answered, by name. A server is
---absent until its session starts a conversation with it.
---@param session integer
---@return table<string, Naive.McpStatus>
function M.status(session)
  local status = {}
  for name, route in pairs(routes[session] or {}) do
    status[name] = route.last or {}
  end
  return status
end

---The account of a server that signs in, to read its state or act on it.
---@param name string
---@param ctx? Naive.AgentContext Defaults to the active session.
---@return Naive.OAuthAccount? account, string? reason
function M.account(name, ctx)
  ctx = ctx or naive.tools.active()
  if not ctx then
    return nil, "Open a session first"
  end
  local spec = (M.resolve(ctx) or {})[name]
  if not spec then
    return nil, ("This session has no MCP server %s"):format(name)
  end
  if not spec.oauth then
    return nil, name .. " has no sign-in · add oauth = true to it"
  end
  return oauth.account(spec.oauth)
end

local function start(name, ctx, account, ready)
  local unwatch, url
  unwatch = account:watch(function(event)
    local status = account:status()
    if status.state == "signing_in" then
      if status.url and status.url ~= url then
        url = status.url
        if ready then
          ready(url)
        end
        naive.notify(("Sign in to %s in the browser · :mcp has the address"):format(name))
      end
      return
    end
    unwatch()
    if ready and not url then
      ready()
    end
    if status.problem then
      naive.notify(("Could not sign in to %s · %s"):format(name, status.problem))
    elseif event == "signed_in" then
      if signed[account] then
        signed[account].refusals = 0
      end
      naive.notify("Signed in to " .. name)
    end
  end)
  local route = (routes[ctx.session] or {})[name]
  account:sign_in { challenge = route and route.account == account and route.challenge or nil }
end

---Open the browser to sign in to a server.
---@param name string
---@param ctx? Naive.AgentContext Defaults to the active session.
function M.sign_in(name, ctx)
  local account, reason = M.account(name, ctx)
  if not account then
    return naive.notify(reason)
  end
  if account:status().state == "signing_in" then
    return
  end
  start(name, ctx or naive.tools.active(), account)
end

---Forget the sign-in of a server.
---@param name string
---@param ctx? Naive.AgentContext Defaults to the active session.
function M.sign_out(name, ctx)
  local account, reason = M.account(name, ctx)
  if not account then
    return naive.notify(reason)
  end
  account:sign_out()
  naive.notify(account:status().problem or ("Signed out of " .. name))
end

---@param values? table<string, string>
---@return string? names Never the values, which can be credentials.
local function names(values)
  local list = {}
  for name in pairs(values or {}) do
    list[#list + 1] = name
  end
  table.sort(list)
  if #list > 0 then
    return table.concat(list, ", ")
  end
end

local function inspect(ctx)
  local order, servers, _, wrong = read(ctx)
  if wrong then
    error(wrong, 0)
  end
  local status, open, items = M.status(ctx.session), routes[ctx.session] or {}, {}
  for _, name in ipairs(order) do
    local spec = servers[name]
    if spec then
      local target = spec.url or table.concat({ spec.command, table.unpack(spec.args or {}) }, " ")
      local private = names(spec.url and spec.headers or spec.env)
      items[#items + 1] = {
        name = name,
        target = target,
        http = spec.url ~= nil,
        private = private,
        relay = spec.relay,
        sign = spec.oauth and oauth.account(spec.oauth):status(),
        last = open[name] and open[name].url == spec.url and status[name] or nil,
      }
    end
  end
  return items
end

local function context(uuid)
  if type(uuid) == "string" then
    return naive.tools.inspect(naive.sessions.list({ uuid = uuid })[1])
  end
end

local function change(args)
  local ctx = context(args.uuid)
  if not ctx then
    return nil, "Session closed"
  end
  local name = args.name
  local account, reason = M.account(name, ctx)
  if not account then
    return nil, reason
  end
  if args.action == "cancel" then
    account:cancel()
  elseif args.action == "out" then
    account:sign_out()
    return { notice = account:status().problem or ("Signed out of " .. name) }
  elseif args.action == "in" then
    if account:status().state == "signing_in" then
      return { url = account:status().url }
    end
    return naive.task.wait(function(done)
      start(name, ctx, account, function(url)
        done { url = url }
      end)
    end)
  end
  return {}
end

naive.on_daemon(function()
  naive.bridge.handle("mcp.change", function(args)
    local ok, result, reason = pcall(change, args)
    if not ok then
      return nil, "Could not update MCP sign-in"
    end
    return result, reason
  end)
  naive.bridge.handle("mcp.inspect", function(uuid)
    local ctx = context(uuid)
    if not ctx then
      return nil, "Session closed"
    end
    local ok, items = pcall(inspect, ctx)
    if not ok then
      if type(items) == "string" and items:match("^MCP server [%w_-]+ · ") then
        return nil, items
      end
      return nil, "Could not resolve MCP servers"
    end
    return items
  end)
end)

---@param seconds integer
local function ago(seconds)
  if seconds < 60 then
    return "just now"
  end
  if seconds < 3600 then
    return ("%d min ago"):format(seconds // 60)
  end
  return ("%d h ago"):format(seconds // 3600)
end

---@param seconds integer
local function within(seconds)
  if seconds < 60 then
    return "in less than a minute"
  end
  if seconds < 3600 then
    return ("in %d min"):format(seconds // 60)
  end
  return ("in %d h"):format(seconds // 3600)
end

function M.show()
  local session = naive.sessions.list({ active = true })[1]
  if not session then
    return naive.notify("Open a session first")
  end
  local items, reason = naive.bridge.call("mcp.inspect", session.uuid)
  if not items then
    return naive.notify(reason)
  end
  local icons = require("naive.conversation").icons
  local accounts, pending = false, nil
  for _, item in ipairs(items) do
    local private = item.private
    local detail = { item.target, "" }
    if private then
      detail[#detail + 1] = ("%s · %s"):format(item.http and "Headers" or "Environment", private)
    end
    local sign = item.sign
    if sign then
      accounts, item.oauth = true, true
      detail[#detail + 1] = "Through Naive · the agent gets a local address and Naive adds the sign-in"
      if sign.state == "signing_in" then
        item.state, item.url, item.pending = "signing in", sign.url, true
        detail[#detail + 1] = "Signing in · finish in the browser, or press Ctrl-x to stop"
        if sign.url and not naive.host.remote then
          pending = true
          detail[#detail + 1] = "If no browser opened, press Ctrl-y to copy this address and open it yourself"
          detail[#detail + 1] = sign.url
        end
      elseif sign.retrying then
        item.state = "retrying"
        detail[#detail + 1] = "Waiting to renew the sign-in" .. (sign.problem and " · " .. sign.problem or "")
      elseif sign.state == "signed_out" then
        item.state, item.icon = sign.problem and "sign-in failed" or "sign in needed", icons.error
        detail[#detail + 1] = sign.problem
            and ("Sign-in failed · %s · press Ctrl-s to try again"):format(sign.problem)
          or "Sign in needed · press Ctrl-s to sign in with the browser"
      else
        local expires = sign.expires_at and " · expires " .. within(math.max(sign.expires_at - oauth.now(), 0)) or ""
        detail[#detail + 1] = "Signed in" .. expires .. (sign.problem and " · " .. sign.problem or "")
      end
    end
    if item.relay and not (sign and sign.state ~= "signed_in") then
      local last = item.last
      if not sign then
        detail[#detail + 1] = "Through Naive · the agent gets a local address and Naive adds the headers"
      end
      if not last then
        item.state = sign and "signed in" or "not used yet"
        detail[#detail + 1] = "Not used yet · this session has to start a conversation first"
      elseif last.ok == nil then
        item.state = sign and "signed in" or "no answer yet"
        detail[#detail + 1] = "No answer yet · Naive has not seen one that says how it is"
      elseif last.ok then
        item.state, item.icon = sign and "signed in" or "reachable", icons.done
        detail[#detail + 1] = "Reachable · answered " .. ago(os.time() - last.at)
      else
        item.state, item.icon = last.problem, icons.error
        local problem = last.problem:gsub("^%l", string.upper) .. (last.hint and " · " .. last.hint or "")
        detail[#detail + 1] = ("%s · %s"):format(problem, ago(os.time() - last.at))
      end
    elseif item.http and not sign then
      detail[#detail + 1] = private and "Direct · the agent receives the headers"
        or "Direct · the agent connects by itself"
    end
    item.detail = table.concat(detail, "\n")
  end
  local function update(name, action)
    if action == "in" and naive.host.remote then
      return naive.notify("Sign in from a client on the same computer as the daemon for the browser callback")
    end
    local result, problem = naive.bridge.call("mcp.change", { uuid = session.uuid, name = name, action = action })
    if not result then
      return naive.notify(problem)
    end
    if result.notice then
      naive.notify(result.notice)
    elseif result.url and naive.role == "client" then
      pcall(oauth.open, result.url)
    end
  end
  ---@param act fun(name: string, item: table)
  local function on_account(act)
    return function(item)
      if not item.oauth then
        return naive.notify(item.name .. " has no sign-in · add oauth = true to it")
      end
      act(item.name, item)
    end
  end
  naive.ui.select(items, {
    header = "MCP servers for this session",
    empty = "No servers · add one with naive.mcp.add",
    action = "close",
    format_item = function(item)
      return item.name, (item.state and item.state .. " · " or "") .. item.target, item.icon
    end,
    preview = function(item)
      return item.detail
    end,
    actions = accounts and {
      { key = "<C-s>", desc = "sign in", run = on_account(function(name)
        update(name, "in")
      end) },
      {
        key = "<C-x>",
        desc = function(item)
          return item and item.pending and "cancel" or "sign out"
        end,
        run = on_account(function(name, item)
          update(name, item.pending and "cancel" or "out")
        end),
      },
      pending and {
        key = "<C-y>",
        desc = "copy URL",
        run = on_account(function(name, item)
          if not item.url then
            return naive.notify(name .. " is not signing in")
          end
          naive.clipboard.write(item.url)
          naive.notify("Copied the sign-in address of " .. name)
        end),
      },
    } or nil,
  }, function() end)
end

return M
