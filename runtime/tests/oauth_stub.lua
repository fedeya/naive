local M = {}
local oauth = require("naive.oauth")

local action
naive.keymap.set("n", "<F9>", function()
  action()
end)

local letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
---@param data string
local function base64url(data)
  local out = {}
  for at = 1, #data, 3 do
    local a, b, c = data:byte(at, at + 2)
    local bits, text = a << 16 | (b or 0) << 8 | (c or 0), ""
    for shift = 18, 0, -6 do
      text = text .. letters:sub((bits >> shift & 63) + 1, (bits >> shift & 63) + 1)
    end
    out[#out + 1] = text:sub(1, c and 4 or b and 3 or 2)
  end
  return table.concat(out)
end

---@param text string
---@return table<string, string>
function M.query(text)
  local params = {}
  for name, value in text:gmatch("([^&=]+)=([^&]*)") do
    params[name] = value:gsub("+", " "):gsub("%%(%x%x)", function(hex)
      return string.char(tonumber(hex, 16))
    end)
  end
  return params
end

---@param status integer
---@param value table
---@param headers? table<string, string>
local function json(status, value, headers)
  return { status = status, headers = headers or {}, body = naive.json.encode(value) }
end

---@class OAuthWorld
---@field requests {url: string, method: string, headers: table<string, string>, body?: string, form: table<string, string>, redirect: boolean}[]
---@field grants table<string, string>[] What the token endpoint received.
---@field routes table<string, fun(request: table): table>
---@field protected table The metadata of the service.
---@field meta table The metadata of the sign-in server.
---@field opened? string The page that the browser was asked to open.
---@field listener? {address: table, handlers: table, closed?: boolean}
---@field listeners integer How many listeners were opened.
---@field clock integer
---@field life integer Seconds that a token lasts.
---@field down? boolean The token endpoint does not answer.
---@field refuse? string The error code that the token endpoint answers.
---@field root string Where the tokens are saved.

---@param app TestApp
---@param opts? {server?: string, issuer?: string}
---@return OAuthWorld
function M.new(app, opts)
  opts = opts or {}
  local server, issuer = opts.server or "https://mcp.example.com/mcp", opts.issuer or "https://auth.example.com"
  local origin = server:match("^(%a+://[^/]+)")
  local world = {
    requests = {},
    grants = {},
    routes = {},
    listeners = 0,
    clock = 1700000000,
    life = 3600,
    server = server,
    issuer = issuer,
    protected = { resource = server, authorization_servers = { issuer }, scopes_supported = { "read", "write" } },
    meta = {
      issuer = issuer,
      authorization_endpoint = issuer .. "/authorize",
      token_endpoint = issuer .. "/token",
      registration_endpoint = issuer .. "/register",
      code_challenge_methods_supported = { "S256" },
    },
  }
  local codes, issued, refresh, registered, timers = {}, 0, nil, 0, {}

  world.routes[origin .. "/.well-known/oauth-protected-resource" .. server:sub(#origin + 1)] = function()
    return json(200, world.protected)
  end
  world.routes[issuer:match("^(%a+://[^/]+)") .. "/.well-known/oauth-authorization-server" .. issuer:match(
    "^%a+://[^/]+(.*)$"
  )] = function()
    return json(200, world.meta)
  end
  world.routes[issuer .. "/register"] = function(request)
    registered = registered + 1
    world.registration = naive.json.decode(request.body)
    return json(201, { client_id = "client-" .. registered })
  end
  world.routes[issuer .. "/token"] = function(request)
    local form = request.form
    world.grants[#world.grants + 1] = form
    if world.down then
      return { error = "error sending request · connection refused" }
    end
    if world.refuse then
      return json(400, { error = world.refuse, error_description = "refused " .. (form.refresh_token or form.code) })
    end
    if form.grant_type == "authorization_code" then
      local code = codes[form.code]
      codes[form.code] = nil
      if
        not code
        or base64url(naive.crypto.sha256(form.code_verifier or "")) ~= code.challenge
        or form.redirect_uri ~= code.redirect
        or form.client_id ~= code.client
        or form.resource ~= code.resource
      then
        return json(400, { error = "invalid_grant" })
      end
    elseif form.grant_type ~= "refresh_token" or form.refresh_token ~= refresh then
      return json(400, { error = "invalid_grant" })
    end
    issued = issued + 1
    refresh = "refresh-" .. issued
    return json(200, {
      access_token = "access-" .. issued,
      token_type = "Bearer",
      expires_in = world.life,
      refresh_token = refresh,
    })
  end

  local real = {
    request = naive.net.request,
    listen = naive.net.listen,
    defer = naive.defer,
    cancel_timer = naive.cancel_timer,
    getenv = os.getenv,
  }
  naive.net.request = function(url, request)
    request = request or {}
    local seen = {
      url = url,
      method = request.method or (request.body and "POST" or "GET"),
      headers = request.headers or {},
      body = request.body,
      form = M.query(request.body or ""),
      redirect = request.redirect ~= false,
    }
    world.requests[#world.requests + 1] = seen
    local route = world.routes[url]
    local response = route and route(seen) or { status = 404, headers = {}, body = "" }
    response.url = url
    return response
  end
  naive.net.listen = function(address, handlers)
    world.listeners = world.listeners + 1
    local listener = { address = address, handlers = handlers }
    function listener.close(self)
      self.closed = true
    end
    world.listener = listener
    if world.busy and world.busy == address.port then
      handlers.on_close("Address already in use")
    else
      handlers.on_open { host = address.host, port = address.port ~= 0 and address.port or 49152 + world.listeners }
    end
    return listener
  end
  naive.defer = function(ms, callback, keep)
    timers[callback] = nil
    if ms < 1000 then
      return real.defer(ms, callback, keep)
    end
    timers[callback] = world.clock + ms // 1000
  end
  naive.cancel_timer = function(callback)
    timers[callback] = nil
    real.cancel_timer(callback)
  end
  oauth.now = function()
    return world.clock
  end
  oauth.open = function(url)
    world.opened = url
  end
  world.root = assert(naive.fs.realpath(assert(naive.fs.tempdir(nil, "naive-oauth-spec-"))))
  os.getenv = function(name)
    if name == "NAIVE_DATA_DIR" then
      return world.root
    end
    return real.getenv(name)
  end

  ---Run inside an action, as timers and network events do in a workspace.
  ---@param run fun()
  function world.act(run)
    local ok, problem
    action = function()
      ok, problem = pcall(run)
    end
    app:feed("<F9>")
    assert(ok, problem)
  end

  ---Move the clock and run the timers that came due.
  ---@param seconds integer
  function world.advance(seconds)
    world.clock = world.clock + seconds
    world.act(function()
      local due = {}
      for callback, at in pairs(timers) do
        if at <= world.clock then
          due[#due + 1] = callback
        end
      end
      for _, callback in ipairs(due) do
        timers[callback] = nil
        callback()
      end
    end)
  end

  ---When the next timer is due, in seconds from now.
  ---@return integer?
  function world.next_timer()
    local soonest
    for _, at in pairs(timers) do
      soonest = math.min(soonest or at, at)
    end
    return soonest and soonest - world.clock
  end

  ---Send one request to the listener, as a browser on this machine would.
  ---@param target string
  ---@return string response
  function world.visit(target)
    local written = {}
    local socket = {
      write = function(_, data)
        written[#written + 1] = data
      end,
      close = function() end,
    }
    world.act(function()
      local handlers = world.listener.handlers.on_connection(socket)
      handlers.on_data("GET " .. target .. " HTTP/1.1\r\nhost: 127.0.0.1\r\n\r\n")
    end)
    return table.concat(written)
  end

  ---What the sign-in page received.
  ---@return table<string, string>
  function world.asked()
    return M.query(assert(world.opened, "no browser opened"):match("%?(.*)$"))
  end

  ---Answer the sign-in page as the user would and follow its redirect.
  ---@param extra? string More of the query, or `error=…` to refuse.
  ---@return string response
  function world.approve(extra)
    local asked = world.asked()
    local target = asked.redirect_uri:match("^http://127%.0%.0%.1:%d+(/.*)$") .. "?state=" .. asked.state
    if not (extra and extra:find("error=", 1, true)) then
      local code = "code-" .. #world.requests
      codes[code] = {
        challenge = asked.code_challenge,
        redirect = asked.redirect_uri,
        client = asked.client_id,
        resource = asked.resource,
      }
      target = target .. "&code=" .. code
    end
    return world.visit(target .. (extra and "&" .. extra or ""))
  end

  ---The requests that went to one address.
  ---@param url string
  function world.to(url)
    local found = {}
    for _, request in ipairs(world.requests) do
      if request.url == url then
        found[#found + 1] = request
      end
    end
    return found
  end

  ---Everything saved for the accounts, as text.
  function world.saved()
    local text = {}
    for _, entry in ipairs(naive.fs.list(naive.paths.data("oauth")) or {}) do
      text[#text + 1] = naive.fs.read(naive.fs.join(naive.paths.data("oauth"), entry.name)) or ""
    end
    return table.concat(text, "\n")
  end

  function world.cleanup()
    naive.net.request, naive.net.listen, naive.defer, os.getenv = real.request, real.listen, real.defer, real.getenv
    naive.cancel_timer = real.cancel_timer
    oauth.now = os.time
    assert(naive.fs.remove(world.root, { recursive = true }))
  end
  return world
end

return M
