-- Sign in to an HTTP service in the browser and keep its tokens in Naive.
-- It follows the authorization part of the Model Context Protocol of
-- 2026-07-28: OAuth 2.1 with PKCE, the metadata of RFC 9728 and RFC 8414,
-- and a redirect to this machine. Any service that publishes the same
-- metadata works, with or without MCP.
local M = {}

-- The name on the consent page of a sign-in server that registers Naive.
M.name = "Naive"
-- The HTTPS address of a Client ID Metadata Document. A sign-in server that
-- supports them receives it as the client ID. Naive publishes none.
---@type string?
M.client_document = nil
-- How long the browser has to come back, in milliseconds.
M.callback_timeout = 5 * 60 * 1000
-- For each request to a sign-in server, in milliseconds.
M.request_timeout = 15000
-- A sign-in server cannot make the workspace hold more than this.
M.max_bytes = 256 * 1024
M.now = os.time

---Open the sign-in page. Replace it to use another browser.
---@param url string
function M.open(url) require("naive.links").external(url) end

---@class Naive.OAuthOptions
---@field name string What the account is called, such as the name of a server.
---@field resource string The address that the token is for.
---@field url? string Service URL for discovery when explicitly asking for a parent resource.
---@field client_id? string For a sign-in server that does not register clients by itself.
---@field client_secret? string Only with `client_id`.
---@field issuer? string The only sign-in server to accept. Needed with a secret when it is on another host.
---@field scopes? string[] What to ask for. Defaults to what the service asks for.
---@field port? integer Where the browser comes back. Defaults to any free port.

---@class Naive.OAuthStatus
---@field state "signed_out"|"signing_in"|"signed_in"
---@field retry_at? integer Earliest automatic retry after a failed renewal.
---@field retrying? boolean A refresh grant is available while the access token is unusable.
---@field renewing? boolean A renewal is in progress.
---@field problem? string Why the last sign-in or renewal failed.
---@field url? string The page to open while signing in.
---@field expires_at? integer When the token ends, in seconds.
---@field renewed_at? integer When the token was issued, in seconds.

-- The codes of RFC 6749. Anything else a server says could repeat a secret.
local codes = {
  invalid_request = true, invalid_client = true, invalid_grant = true, unauthorized_client = true,
  unsupported_grant_type = true, invalid_scope = true, access_denied = true, unsupported_response_type = true,
  server_error = true, temporarily_unavailable = true, invalid_target = true,
}

local letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"

---@param data string
---@param url? boolean The alphabet for addresses, without padding.
local function base64(data, url)
  local alphabet, out = letters .. (url and "-_" or "+/"), {}
  for at = 1, #data, 3 do
    local a, b, c = data:byte(at, at + 2)
    local bits, text = a << 16 | (b or 0) << 8 | (c or 0), ""
    for shift = 18, 0, -6 do
      local index = (bits >> shift & 63) + 1
      text = text .. alphabet:sub(index, index)
    end
    local kept = c and 4 or b and 3 or 2
    out[#out + 1] = text:sub(1, kept) .. (url and "" or ("="):rep(4 - kept))
  end
  return table.concat(out)
end

---@param text string
local function encode(text)
  return (text:gsub("[^%w%-%._~]", function(char) return ("%%%02X"):format(char:byte()) end))
end

---@param text string
local function decode(text)
  return (text:gsub("+", " "):gsub("%%(%x%x)", function(hex) return string.char(tonumber(hex, 16)) end))
end

---@param params table<string, string>
local function form(params)
  local names, pairs_ = {}, {}
  for name in pairs(params) do names[#names + 1] = name end
  table.sort(names)
  for i, name in ipairs(names) do pairs_[i] = encode(name) .. "=" .. encode(params[name]) end
  return table.concat(pairs_, "&")
end

---@param text string
---@return table<string, string> params The first value of each name.
local function query(text)
  local params = {}
  for pair in text:gmatch("[^&]+") do
    local name, value = pair:match("^([^=]*)=?(.*)$")
    name = decode(name)
    if params[name] == nil then params[name] = decode(value) end
  end
  return params
end

-- Compare every byte, so the time taken says nothing about the secret.
---@param a string
---@param b string
local function same(a, b)
  if #a ~= #b then return false end
  local diff = 0
  for i = 1, #a do diff = diff | (a:byte(i) ~ b:byte(i)) end
  return diff == 0
end

---@param url unknown
---@return {scheme: string, host: string, origin: string, path: string}?
local function parse(url)
  if type(url) ~= "string" or url:find("[%s%c#]") or url:find("\\", 1, true) then return end
  local scheme, authority, rest = url:match("^(%a[%w+.-]*)://([^/?#]+)(.*)$")
  -- A name and password in an address would travel to whoever reads it.
  if not scheme or authority:find("@", 1, true) then return end
  scheme, authority = scheme:lower(), authority:lower()
  local host, port = authority:match("^(.-):(%d+)$")
  host = host or authority
  if port == (scheme == "https" and "443" or scheme == "http" and "80") then port = nil end
  return {
    scheme = scheme, host = host, path = rest:match("^[^?#]*"),
    origin = scheme .. "://" .. host .. (port and ":" .. port or ""),
  }
end

---@param host string
local function loopback(host)
  return host == "localhost" or host == "127.0.0.1" or host == "[::1]"
end

-- Refuse ambiguous numeric spellings instead of applying a different
-- interpretation from the HTTP client (short, decimal, octal and hex IPv4).
local function private_host(host)
  host = host:gsub("%.+$", "")
  if host == "localhost" or host:match("%.localhost$") then return true end
  if host:sub(1, 1) == "[" then
    -- Only native global unicast addresses. This also excludes IPv4-mapped
    -- literals, loopback, unspecified, link-local and unique local addresses.
    return not host:match("^%[[23]%x%x%x:[%x:]+%]$")
  end
  if not host:match("^[a-z0-9%.%-]+$") then return true end
  local last = host:match("([^.]+)$") or ""
  if not last:match("^%d+$") and not last:match("^0x%x*$") then return false end
  local a, b, c, d = host:match("^(%d+)%.(%d+)%.(%d+)%.(%d+)$")
  if not a then return true end
  for _, part in ipairs({ a, b, c, d }) do
    if part:match("^0%d") or tonumber(part) > 255 then return true end
  end
  a, b = tonumber(a), tonumber(b)
  return a == 0 or a == 10 or a == 127 or a >= 224 or a == 169 and b == 254
    or a == 172 and b >= 16 and b <= 31 or a == 192 and b == 168 or a == 100 and b >= 64 and b <= 127
end

-- Match complete path segments. A sibling or a query can't describe the
-- service. Discovery may name a parent, but cannot select the token audience.
local function covers(resource, url)
  local parent, service = parse(resource), parse(url)
  if not parent or not service or parent.origin ~= service.origin then return false end
  if resource == url then return true end
  if resource:find("?", 1, true) then return false end
  local path = parent.path:gsub("/$", "")
  return service.path == path or service.path:sub(1, #path + 1) == path .. "/"
end

local function allowed(url)
  local parts = parse(url)
  return parts and (parts.scheme == "https" or parts.scheme == "http" and loopback(parts.host))
end

-- The plugin can name internal hosts. A remote document cannot introduce
-- another private literal. A DNS name could still resolve to a private address.
local function trusted(url, account)
  if not allowed(url) then return false end
  local host = parse(url).host
  return account.hosts[host] or not private_host(host)
end

---What a `WWW-Authenticate` header asks for, such as `resource_metadata`,
---`scope` and `error`.
---@param header? string
---@return table<string, string>
function M.challenge(header)
  local params = {}
  if type(header) ~= "string" then return params end
  local function keep(name, value)
    name = name:lower()
    if params[name] == nil then params[name] = value end
    return " "
  end
  local rest = header:gsub('([%w_%-]+)%s*=%s*"([^"]*)"', keep)
  for name, value in rest:gmatch("([%w_%-]+)%s*=%s*([^%s,]+)") do keep(name, value) end
  return params
end

-- A failure that the user can read. Anything else is a bug in this file.
local safe = {}
---@param problem string
local function fail(problem) error({ [safe] = problem }, 0) end

---@param url string
---@param opts? Naive.RequestOptions
---@return Naive.Response
local function request(url, opts)
  opts = opts or {}
  -- A redirect would carry the request to an address that nobody checked.
  opts.redirect, opts.timeout, opts.max_bytes = false, opts.timeout or M.request_timeout, M.max_bytes
  return naive.net.request(url, opts)
end

---@param url string
---@return table? document A JSON object, or nothing.
local function document(url)
  local response = request(url, { headers = { accept = "application/json" } })
  if response.error or response.status ~= 200 then return end
  local value = naive.json.decode(response.body)
  if type(value) == "table" and not naive.json.is_array(value) then return value end
end

---@param value unknown
---@return string[]? list
local function strings(value)
  if type(value) ~= "table" then return end
  local list = {}
  for _, item in ipairs(value) do
    if type(item) == "string" and item ~= "" then list[#list + 1] = item end
  end
  return #list > 0 and list or nil
end

---@class Naive.OAuthAccount
---@field name string
---@field resource string
---@field private opts Naive.OAuthOptions
---@field private file string
---@field private hosts table<string, boolean>
---@field private record? table
---@field private attempt? table
---@field private problem? string
---@field private renewing? boolean
---@field private retry? {record: table, at: integer}
---@field private renewal? Naive.Task
---@field private watchers table<function, boolean>
---@field private renew function
local Account = {}
Account.__index = Account

---@type table<string, Naive.OAuthAccount>
local accounts = {}

---@param self Naive.OAuthAccount
local function changed(self, event)
  for watcher in pairs(self.watchers) do
    if not pcall(watcher, event) then naive.notify("OAuth · could not update a sign-in watcher") end
  end
end

local function bearer(value)
  return type(value) == "string" and value:find("^[%w%._~+/%-]+=*$") ~= nil
end

---@param self Naive.OAuthAccount
---@return table? record
local function read(self)
  local text = naive.fs.read(self.file)
  local record = text and naive.json.decode(text)
  -- A file for another account, or one that nobody can read, is no sign-in.
  if type(record) ~= "table" or record.name ~= self.name or record.resource ~= self.resource then return end
  local app = record.client
  if type(app) ~= "table" or type(app.id) ~= "string" or app.id == "" then return end
  if not trusted(record.issuer, self) or app.issuer ~= record.issuer then return end
  if self.opts.issuer and self.opts.issuer ~= record.issuer then return end
  if app.method ~= "none" and app.method ~= "client_secret_post" and app.method ~= "client_secret_basic" then return end
  if app.registered ~= nil and type(app.registered) ~= "boolean" then return end
  if app.secret ~= nil and type(app.secret) ~= "string" then return end
  if app.expires_at ~= nil and math.type(app.expires_at) ~= "integer" then return end
  if app.registered or app.redirect ~= nil then
    local port = type(app.redirect) == "string" and tonumber(app.redirect:match("^http://127%.0%.0%.1:(%d+)/callback$"))
    if not port or port < 1 or port > 65535 then return end
  end
  if record.scope ~= nil and type(record.scope) ~= "string" then return end
  if record.refresh_token ~= nil and (type(record.refresh_token) ~= "string" or record.refresh_token == "") then return end
  if record.access_token ~= nil and not bearer(record.access_token) then return end
  if record.expires_at ~= nil and math.type(record.expires_at) ~= "integer" then return end
  if record.renewed_at ~= nil and math.type(record.renewed_at) ~= "integer" then return end
  if record.revocation_endpoint ~= nil and not trusted(record.revocation_endpoint, self) then return end
  if record.access_token or record.refresh_token then
    if not trusted(record.token_endpoint, self) then return end
    if record.target ~= self.opts.resource then return end
    if record.declared and not covers(record.declared, self.resource) then return end
  end
  return record
end

---@param self Naive.OAuthAccount
local function write(self)
  self.record.name, self.record.resource = self.name, self.resource
  local ok = naive.fs.write(self.file, naive.json.encode(self.record), { mode = "600" })
  if not ok then fail("could not save the sign-in") end
end

---Renew a while before the token ends, for as long as somebody watches.
---@param self Naive.OAuthAccount
---@param after? integer Seconds to wait instead.
local function schedule(self, after)
  local record = self.record
  if after and record then self.retry = { record = record, at = M.now() + after } end
  if not (record and next(self.watchers)) then return end
  if self.retry and self.retry.record == record then
    naive.defer(math.max(1, self.retry.at - M.now()) * 1000, self.renew)
    return
  end
  if not record.expires_at then return end
  local life = record.expires_at - (record.renewed_at or M.now())
  local lead = record.refresh_token and math.min(300, math.max(life // 5, 1)) or 0
  -- A token that lives for seconds should not keep the workspace busy.
  local wait = math.min(math.max(record.expires_at - lead - M.now(), 1), 86400 * 20)
  naive.defer(wait * 1000, self.renew)
end

---The sign-in server of the service and what it supports.
---@param self Naive.OAuthAccount
---@param asked table<string, string> The challenge of the service, if it sent one.
---@return {issuer: string, meta: table, resource: string, scopes?: string[]}
local function discover(self, asked)
  local target = assert(parse(self.resource))
  local path = target.path:gsub("/+$", "")
  local well = target.origin .. "/.well-known/oauth-protected-resource"
  local described, other
  local function look(place)
    local found = trusted(place, self) and document(place)
    if not found then return end
    if covers(found.resource, self.resource) and strings(found.authorization_servers) then
      described = found
    else
      other = true
    end
  end
  if asked.resource_metadata then look(asked.resource_metadata) end
  if not described and path ~= "" then look(well .. path) end
  if not described and asked.resource_metadata ~= well then look(well) end
  if not described and not asked.resource_metadata and not self.opts.issuer then
    local probe = request(self.resource, { method = "GET", timeout = 5000, headers = { accept = "application/json" } })
    local challenge = not probe.error and M.challenge(probe.headers["www-authenticate"])
    if challenge and challenge.resource_metadata then
      asked.scope = asked.scope or challenge.scope
      look(challenge.resource_metadata)
    end
  end
  if not described and not other and self.opts.issuer then
    described = { resource = self.resource, authorization_servers = { self.opts.issuer } }
  end
  if not described then
    fail(other and "its sign-in details describe another server" or "it offers no sign-in that Naive can use")
  end

  local servers, issuer = strings(described.authorization_servers), nil
  for _, server in ipairs(servers) do
    if server == self.opts.issuer then issuer = server end
  end
  if self.opts.issuer and not issuer then fail("it names another sign-in server than the one you set") end
  issuer = issuer or servers[1]
  if not trusted(issuer, self) or issuer:find("?", 1, true) then fail("its sign-in server does not use HTTPS") end

  local at = assert(parse(issuer))
  local tenant = at.path:gsub("/+$", "")
  local wells = {
    at.origin .. "/.well-known/oauth-authorization-server" .. tenant,
    at.origin .. "/.well-known/openid-configuration" .. tenant,
  }
  if tenant ~= "" then wells[3] = at.origin .. tenant .. "/.well-known/openid-configuration" end
  local meta
  for _, well in ipairs(wells) do
    local found = document(well)
    -- Metadata that names another issuer could belong to anyone.
    if found and found.issuer == issuer then
      meta = found
      break
    end
  end
  if not meta then fail("its sign-in server could not be read") end
  for _, name in ipairs({ "authorization_endpoint", "token_endpoint" }) do
    if not trusted(meta[name], self) then fail("its sign-in server does not use HTTPS") end
  end
  local supports_pkce = false
  for _, value in ipairs(strings(meta.code_challenge_methods_supported) or {}) do
    if value == "S256" then supports_pkce = true end
  end
  if not supports_pkce then
    fail("its sign-in server does not protect the sign-in with PKCE")
  end
  if not trusted(meta.registration_endpoint, self) then meta.registration_endpoint = nil end
  if not trusted(meta.revocation_endpoint, self) then meta.revocation_endpoint = nil end
  return { issuer = issuer, meta = meta, resource = self.opts.resource, declared = described.resource,
    scopes = strings(described.scopes_supported) }
end

---How a client with a secret proves itself to the token endpoint.
---@param meta table
local function method(meta)
  local offered = strings(meta.token_endpoint_auth_methods_supported)
  local listed = " " .. table.concat(offered or { "client_secret_basic" }, " ") .. " "
  if listed:find(" client_secret_basic ", 1, true) or not listed:find(" client_secret_post ", 1, true) then
    return "client_secret_basic"
  end
  return "client_secret_post"
end

---The client that signs in: the configured one, the published document, the
---one registered before for this sign-in server, or a new registration.
---@param self Naive.OAuthAccount
---@param found {issuer: string, meta: table}
---@param redirect string
---@return {id: string, secret?: string, method: string, issuer: string, redirect?: string, registered?: boolean}
local function client(self, found, redirect)
  local opts, meta = self.opts, found.meta
  if opts.client_id then
    local before = self.record and self.record.issuer
    -- Credentials belong to the sign-in server that they were made for.
    if before and before ~= found.issuer then fail("its sign-in server changed · sign out to accept the new one") end
    local origin = assert(parse(found.issuer)).origin
    -- A secret only goes to a server that you named or that the service runs.
    if opts.client_secret and not opts.issuer and origin ~= assert(parse(self.resource)).origin then
      fail("its sign-in server is on another host · set issuer to trust it with the client secret")
    end
    return {
      id = opts.client_id, secret = opts.client_secret, issuer = found.issuer,
      method = opts.client_secret and method(meta) or "none",
    }
  end
  if M.client_document and meta.client_id_metadata_document_supported == true then
    return { id = M.client_document, method = "none", issuer = found.issuer }
  end
  local known = self.record and self.record.client
  local expired = known and known.expires_at and known.expires_at ~= 0 and known.expires_at <= M.now()
  if known and known.registered and known.issuer == found.issuer and known.redirect == redirect and not expired then
    return known
  end
  if not meta.registration_endpoint then
    fail("its sign-in server does not register clients · set a client_id")
  end
  local response = request(meta.registration_endpoint, {
    method = "POST", headers = { ["content-type"] = "application/json", accept = "application/json" },
    body = naive.json.encode({
      client_name = M.name, redirect_uris = { redirect }, application_type = "native",
      grant_types = { "authorization_code", "refresh_token" }, response_types = { "code" },
      token_endpoint_auth_method = "none",
    }),
  })
  local answer = not response.error and naive.json.decode(response.body)
  if type(answer) ~= "table" or type(answer.client_id) ~= "string" or response.status >= 300 then
    fail("its sign-in server refused to register Naive · set a client_id")
  end
  local secret = type(answer.client_secret) == "string" and answer.client_secret or nil
  local chosen = answer.token_endpoint_auth_method
  return {
    id = answer.client_id, secret = secret, issuer = found.issuer, redirect = redirect, registered = true,
    method = not secret and "none" or chosen == "client_secret_post" and chosen or "client_secret_basic",
    expires_at = secret and tonumber(answer.client_secret_expires_at) or nil,
  }
end

---Ask the token endpoint for tokens.
---@param endpoint string
---@param app {id: string, secret?: string, method: string}
---@param params table<string, string>
---@return table? tokens, string? code The standard error code, if the server gave one.
local function grant(endpoint, app, params)
  local headers = { ["content-type"] = "application/x-www-form-urlencoded", accept = "application/json" }
  params.client_id = app.id
  if app.secret and app.method == "client_secret_post" then
    params.client_secret = app.secret
  elseif app.secret then
    headers.authorization = "Basic " .. base64(encode(app.id) .. ":" .. encode(app.secret))
  end
  local response = request(endpoint, { method = "POST", headers = headers, body = form(params) })
  if response.error then return nil, nil end
  local answer = naive.json.decode(response.body)
  if type(answer) ~= "table" then return nil, nil end
  local kind = answer.token_type
  if response.status == 200 and bearer(answer.access_token)
      and (kind == nil or type(kind) == "string" and kind:lower() == "bearer") then
    return answer
  end
  return nil, codes[answer.error] and answer.error or nil
end

-- Revocation is best effort. Never revoke a token adopted by a different
-- workspace, even if the issuer repeated it in a late response.
local function revoke(self, endpoint, app, tokens, kept)
  if not tokens or not trusted(endpoint, self) then return end
  local secret = app.secret or app.method ~= "none" and app.id == self.opts.client_id and self.opts.client_secret or nil
  local client = { id = app.id, secret = secret, method = app.method }
  for _, field in ipairs({ "refresh_token", "access_token" }) do
    local token = tokens[field]
    if type(token) == "string" and not (kept and kept[field] == token) then
      naive.task.spawn(function() pcall(grant, endpoint, client, { token = token }) end)
    end
  end
end

---@param record table
---@param tokens table
local function keep(record, tokens)
  local life = tonumber(tokens.expires_in)
  if life and (life < 1 or life > 2147483647) then fail("invalid token lifetime") end
  record.access_token, record.renewed_at = tokens.access_token, M.now()
  record.expires_at = life and life > 0 and M.now() + math.floor(life) or nil
  -- A server that sends no new one expects the old one again.
  if type(tokens.refresh_token) == "string" and tokens.refresh_token ~= "" then record.refresh_token = tokens.refresh_token end
  if type(tokens.scope) == "string" then record.scope = tokens.scope end
end

---@param name string
---@param title string
---@param text string
local function page(name, title, text)
  local function plain(value) return (value:gsub("[&<>\"']", function(char) return ("&#%d;"):format(char:byte()) end)) end
  local body = ("<!doctype html><meta charset=\"utf-8\"><title>%s</title>"
    .. "<body style=\"font-family: system-ui; margin: 4rem auto; max-width: 32rem\"><h1>%s</h1><p>%s</p>")
    :format(plain(title), plain(title), plain(text:gsub("NAME", function() return name end)))
  return body
end

---@param status string
---@param body string
local function reply(status, body)
  return table.concat({
    "HTTP/1.1 " .. status, "content-type: text/html; charset=utf-8", "content-length: " .. #body,
    "cache-control: no-store", "referrer-policy: no-referrer", "connection: close", "", body,
  }, "\r\n")
end

-- Only name a validated parent of the requested audience. Never echo an
-- issuer's error description into the inspector.
local function target_hint(code, declared, resource)
  if code == "invalid_target" and declared ~= resource and covers(declared, resource) then
    return ('invalid_target · to allow the wider resource set oauth = { resource = %q }'):format(declared)
  end
end

---Read what the browser brought back. Only the request of this sign-in ends
---the wait. Anything else gets an answer and changes nothing.
---@param self Naive.OAuthAccount
---@param attempt table
---@param target string The request target, such as `/callback?code=…`.
---@return string status, string body
local function receive(self, attempt, target)
  local path, text = target:match("^([^?]*)%??(.*)$")
  if path ~= "/callback" then return "404 Not Found", page(self.name, "Nothing here", "This address belongs to Naive.") end
  local params = query(text)
  if not attempt.finish or not params.state or not same(params.state, attempt.state) then
    return "400 Bad Request", page(self.name, "Not this sign-in", "Naive did not start this sign-in. Start it again from Naive.")
  end
  local done = attempt.finish
  attempt.finish = nil
  local meta = attempt.found.meta
  -- Checked before the code or an error is believed, as RFC 9207 asks.
  if params.iss ~= nil and params.iss ~= attempt.found.issuer
      or params.iss == nil and meta.authorization_response_iss_parameter_supported == true then
    done(nil, "the answer came from another sign-in server")
  elseif params.error then
    local declined = params.error == "access_denied"
    done(nil, target_hint(params.error, attempt.found.declared, attempt.found.resource) or declined and "the sign-in was declined"
      or "the sign-in server refused" .. (codes[params.error] and " (" .. params.error .. ")" or ""))
  elseif not params.code or params.code == "" then
    done(nil, "the sign-in did not finish")
  else
    done(params.code)
    return "200 OK", page(self.name, "Almost done", "Naive received the answer for NAME. You can close this tab.")
  end
  return "200 OK", page(self.name, "Not signed in", "The sign-in to NAME did not finish. Return to Naive to see why.")
end

---@param self Naive.OAuthAccount
---@param attempt table
---@param port integer
---@return integer? port, string? reason
local function listen(self, attempt, port)
  return naive.task.wait(function(opened)
    attempt.listener = naive.net.listen({ host = "127.0.0.1", port = port }, {
      on_open = function(address) opened(address.port) end,
      on_close = function(reason)
        opened(nil, reason or "closed")
        if attempt.finish then attempt.finish(nil, "the sign-in could not wait for the browser") end
      end,
      on_connection = function(socket)
        local head = ""
        return {
          on_data = function(data)
            if not head then return end
            head = head .. data
            local target = head:match("^GET (%S+) HTTP/1%.[01]\r\n")
            local complete = head:find("\r\n\r\n", 1, true)
            if not complete and #head < 16384 then return end
            local status, body = "400 Bad Request", page(self.name, "Nothing here", "This address belongs to Naive.")
            if complete and target then status, body = receive(self, attempt, target) end
            head = nil
            socket:write(reply(status, body))
            socket:close()
          end,
        }
      end,
    })
  end)
end

---@param self Naive.OAuthAccount
---@param attempt table
---@param asked table<string, string>
local function sign_in(self, attempt, asked)
  -- Signing out or starting again leaves this attempt without an account.
  local function current()
    if self.attempt ~= attempt then error(attempt, 0) end
  end
  local found = discover(self, asked)
  attempt.found = found
  current()

  local known = self.record and self.record.client
  local kept = known and known.redirect and tonumber(known.redirect:match(":(%d+)/callback$"))
  local port = listen(self, attempt, self.opts.port or kept or 0)
  if not port and not self.opts.port and kept then
    -- Another program took the port of the last sign-in.
    port = listen(self, attempt, 0)
  end
  if not port then fail("could not listen for the browser") end
  current()
  local redirect = ("http://127.0.0.1:%d/callback"):format(port)

  local app = client(self, found, redirect)
  current()
  if app.registered and not (self.record and self.record.access_token) then
    -- Another try reuses the registration, whatever happens to this one.
    self.record = { client = app, issuer = found.issuer, scope = self.record and self.record.scope }
    write(self)
  end
  local verifier = base64(naive.crypto.random(32), true)
  attempt.state = base64(naive.crypto.random(32), true)
  local scopes = self.opts.scopes
  if asked.scope or not scopes then
    -- What the service asked for now, with what it had granted before.
    local wanted, seen = {}, {}
    local source = asked.scope or (found.scopes and table.concat(found.scopes, " ")) or ""
    for scope in (source .. " " .. (asked.scope and self.record and self.record.scope or "")):gmatch("%S+") do
      if not seen[scope] then wanted[#wanted + 1], seen[scope] = scope, true end
    end
    local offline = " " .. table.concat(strings(found.meta.scopes_supported) or {}, " ") .. " "
    if #wanted > 0 and not seen.offline_access and offline:find(" offline_access ", 1, true) then
      wanted[#wanted + 1] = "offline_access"
    end
    scopes = wanted
  end
  local params = {
    response_type = "code", client_id = app.id, redirect_uri = redirect, state = attempt.state,
    code_challenge = base64(naive.crypto.sha256(verifier), true), code_challenge_method = "S256",
    resource = found.resource,
  }
  if #scopes > 0 then params.scope = table.concat(scopes, " ") end
  local endpoint = found.meta.authorization_endpoint
  attempt.url = endpoint .. (endpoint:find("?", 1, true) and "&" or "?") .. form(params)
  changed(self)

  -- Opening a browser can take a moment, and the wait starts either way.
  naive.task.spawn(function() pcall(M.open, attempt.url) end)
  local code, problem = naive.task.wait(function(done)
    attempt.finish = done
    attempt.expire = function() done(nil, "the sign-in took too long · start again") end
    naive.defer(M.callback_timeout, attempt.expire)
  end)
  attempt.url = nil
  current()
  if not code then fail(problem) end

  local tokens, refused = grant(found.meta.token_endpoint, app, {
    grant_type = "authorization_code", code = code, redirect_uri = redirect, code_verifier = verifier,
    resource = found.resource,
  })
  if self.attempt ~= attempt then
    revoke(self, found.meta.revocation_endpoint, app, tokens, self.record)
    return
  end
  if not tokens then
    fail(target_hint(refused, found.declared, found.resource) or refused and ("the sign-in server refused the answer (%s)"):format(refused)
      or "the sign-in server did not issue a token")
  end
  local record = {
    issuer = found.issuer, token_endpoint = found.meta.token_endpoint, target = found.resource, declared = found.declared,
    revocation_endpoint = found.meta.revocation_endpoint,
    -- A secret from the configuration stays there.
    client = app.registered and app or { id = app.id, method = app.method, issuer = app.issuer },
    scope = params.scope,
  }
  keep(record, tokens)
  local previous = self.record
  self.record = record
  if not pcall(write, self) then
    self.record = previous
    revoke(self, found.meta.revocation_endpoint, app, tokens, previous)
    fail("could not save the sign-in")
  end
  self.blocked, self.retry = nil, nil
  schedule(self)
end

---@param attempt table
local function shut(attempt)
  local listener, finish, expire = attempt.listener, attempt.finish, attempt.expire
  attempt.listener, attempt.finish, attempt.expire = nil, nil, nil
  if finish then finish(nil, "cancelled") end
  if listener then listener:close() end
  -- Run the timer now, when it has nothing left to end.
  if expire then naive.defer(0, expire) end
end

---Start the sign-in in the browser. `watch` reports each step.
---@param opts? {challenge?: string} The `WWW-Authenticate` header that the service last sent.
function Account:sign_in(opts)
  if self.attempt then return end
  local attempt = {}
  self.attempt, self.problem = attempt, nil
  changed(self)
  naive.task.spawn(function()
    local ok, problem = pcall(sign_in, self, attempt, M.challenge(opts and opts.challenge))
    shut(attempt)
    -- Another attempt or a sign-out replaced this one, and owns the state now.
    if self.attempt ~= attempt then return end
    self.attempt = nil
    if not ok then
      self.problem = type(problem) == "table" and rawget(problem, safe) or "the sign-in failed"
    end
    changed(self, ok and "signed_in" or nil)
  end)
end

---Stop waiting for the browser.
function Account:cancel()
  local attempt = self.attempt
  if not attempt then return end
  self.attempt = nil
  shut(attempt)
  changed(self)
end

---@param self Naive.OAuthAccount
local function acquire(self)
  local lock, _, code = naive.fs.lock(self.file .. ".lock")
  for _ = 1, M.request_timeout // 250 + 8 do
    if lock or code ~= "locked" then break end
    -- Another workspace is renewing the same sign-in.
    naive.sleep(250)
    lock, _, code = naive.fs.lock(self.file .. ".lock")
  end
  return lock
end

local function same_grant(a, b)
  return a and b and a.access_token == b.access_token and a.refresh_token == b.refresh_token
end

local function renew(self)
  local before = self.record
  local lock = acquire(self)
  if not lock then fail("could not lock the sign-in") end
  local ok, problem = pcall(function()
    if self.record ~= before then return end
    local saved = read(self)
    if not same_grant(before, saved) then
      -- Someone else renewed it or signed out. Theirs is the current one.
      if self.record == before then self.record = saved end
      return
    end
    local app = before.client
    local secret = app.secret or app.method ~= "none" and app.id == self.opts.client_id and self.opts.client_secret or nil
    if not trusted(before.token_endpoint, self) then fail("its sign-in server does not use HTTPS") end
    local tokens, refused = grant(before.token_endpoint, { id = app.id, secret = secret, method = app.method }, {
      grant_type = "refresh_token", refresh_token = before.refresh_token, resource = before.target,
    })
    -- A different workspace can sign out while this request is in flight.
    local latest = read(self)
    if self.record ~= before or not same_grant(before, latest) then
      revoke(self, before.revocation_endpoint, app, tokens, latest)
      if self.record == before then self.record = latest end
      return
    end
    if tokens then
      keep(before, tokens)
      write(self)
    elseif refused == "invalid_grant" then
      -- The server ended it. Keep the client for the next sign-in.
      self.record = { client = before.client, issuer = before.issuer, scope = before.scope }
      write(self)
      fail("the sign-in ended · sign in again")
    else
      fail(target_hint(refused, before.declared, before.target) or refused and ("the sign-in server refused to renew (%s)"):format(refused) or "could not renew the sign-in")
    end
  end)
  lock:release()
  if not ok then error(problem, 0) end
end

---Renew the token now. Calls made while one is running join it.
---@return boolean started False without a way to renew, which needs a new sign-in.
---@return Naive.Task? renewal Join to wait for this renewal.
---@param rejected? boolean The service has already refused this token.
function Account:refresh(rejected)
  if not (self.record and self.record.refresh_token) then return false end
  if rejected then self.rejected = true end
  if self.renewing then return true, self.renewal end
  self.renewing, self.retry = true, nil
  local previous = self.record
  local task = naive.task.spawn(function()
    local ok, problem = pcall(renew, self)
    self.renewal = nil
    self.renewing = nil
    local refused = self.rejected
    self.rejected = nil
    if not ok and self.record ~= previous and (not self.record or self.record.access_token) then return end
    if ok then
      self.problem, self.blocked = nil, nil
      schedule(self)
    else
      self.problem = type(problem) == "table" and rawget(problem, safe) or "could not renew the sign-in"
      -- A rejected or expired access token cannot authorize requests. Keep
      -- the shared grant intact through an outage or a busy file lock.
      local record = self.record
      if record and record.refresh_token then
        if refused then self.blocked = record end
        local left = record.expires_at and record.expires_at - M.now()
        schedule(self, left and left > 0 and math.min(60, left) or 60)
      end
    end
    changed(self)
  end)
  if self.renewing then self.renewal = task end
  return true, task
end

---Forget the tokens and keep the rest, for a service that refuses them.
---@param problem? string What `status` should say.
function Account:forget(problem)
  local record = self.record
  if not (record and record.access_token) then return end
  local lock = acquire(self)
  if not lock then
    self.blocked, self.problem = record, "could not lock the sign-in"
    schedule(self, 60)
  else
    local saved = read(self)
    if self.record == record and same_grant(record, saved) then
      self.record = { client = record.client, issuer = record.issuer, scope = record.scope }
      self.problem = problem
      pcall(write, self)
    elseif self.record == record then
      self.record, self.problem = saved, nil
      schedule(self)
    end
    lock:release()
  end
  changed(self)
end

---Read the sign-in again, for one that another workspace changed.
function Account:reload()
  if self.attempt or self.renewing then return end
  local saved, record = read(self), self.record
  if saved == record or same_grant(saved, record) then return end
  self.record, self.problem, self.retry, self.blocked = saved, nil, nil, nil
  schedule(self)
  changed(self)
end

---Forget the sign-in and tell the sign-in server, if it listens.
function Account:sign_out()
  local record, attempt = self.record, self.attempt
  self.record, self.attempt, self.problem = nil, nil, nil
  if attempt then shut(attempt) end
  local removed, _, why = naive.fs.remove(self.file)
  if not removed and why ~= "not_found" then self.problem = "could not remove the saved sign-in" end
  changed(self)
  self.blocked, self.retry = nil, nil
  if record then revoke(self, record.revocation_endpoint, record.client, record) end
end

---The access token, or nothing while signed out. Send it as
---`Authorization: Bearer <token>` and only to `resource`.
---@return string? token
function Account:token()
  local record = self.record
  if not record or self.blocked == record or record.expires_at and record.expires_at <= M.now() then return nil end
  return record.access_token
end

---@return Naive.OAuthStatus
function Account:status()
  local record, attempt = self.record, self.attempt
  local signed = self:token() ~= nil
  return {
    state = attempt and "signing_in" or signed and "signed_in" or "signed_out",
    retry_at = self.retry and self.retry.record == record and self.retry.at or nil,
    retrying = not signed and record and record.refresh_token and true or nil,
    renewing = self.renewing, problem = self.problem, url = attempt and attempt.url or nil,
    expires_at = signed and record.expires_at or nil, renewed_at = signed and record.renewed_at or nil,
  }
end

---Run `changed` after every change. While somebody watches, the token is
---renewed before it ends.
---@param watcher fun(event?: "signed_in")
---@return fun() unwatch
function Account:watch(watcher)
  assert(type(watcher) == "function", "expected a function")
  self.watchers[watcher] = true
  schedule(self)
  return function() self.watchers[watcher] = nil end
end

---Raise an error that names the wrong option. It changes nothing.
---@param opts Naive.OAuthOptions
function M.check(opts)
  assert(type(opts) == "table" and type(opts.name) == "string" and opts.name ~= "", "expected a name")
  assert(allowed(opts.resource), "resource must be an HTTPS address, or HTTP on this machine")
  if opts.url then
    assert(allowed(opts.url) and covers(opts.resource, opts.url), "resource must be the server URL or a parent on the same origin")
  end
  for _, field in ipairs({ "client_id", "client_secret", "issuer" }) do
    assert(opts[field] == nil or type(opts[field]) == "string" and opts[field] ~= "", field .. " must be text")
  end
  assert(not opts.client_secret or opts.client_id, "client_secret needs a client_id")
  assert(opts.scopes == nil or type(opts.scopes) == "table", "scopes must be a list of text")
  for _, scope in ipairs(opts.scopes or {}) do
    assert(type(scope) == "string" and scope:find("^%S+$"), "scopes must be a list of text")
  end
  assert(opts.port == nil or math.type(opts.port) == "integer" and opts.port > 0 and opts.port < 65536,
    "port must be a number from 1 to 65535")
end

---Accounts are shared by name, address, audience, pinned issuer and configured client ID.
---@param opts Naive.OAuthOptions
---@return Naive.OAuthAccount
function M.account(opts)
  M.check(opts)
  local url = opts.url or opts.resource
  local identity = { url, opts.name, opts.issuer or "", opts.client_id or "" }
  if opts.resource ~= url then identity[5] = opts.resource end
  local key = naive.json.encode(identity)
  local account = accounts[key]
  if not account then
    local digest = naive.crypto.sha256(key):sub(1, 16):gsub(".", function(char) return ("%02x"):format(char:byte()) end)
    local host = parse(url).host
    local hosts = { [host] = true }
    if loopback(host) then
      hosts.localhost, hosts["127.0.0.1"], hosts["[::1]"] = true, true, true
    end
    local issuer = parse(opts.issuer)
    if issuer then hosts[issuer.host] = true end
    account = setmetatable({
      name = opts.name, resource = url, opts = opts, watchers = {},
      file = naive.fs.join(naive.paths.data("oauth"), digest .. ".json"),
      hosts = hosts,
    }, Account)
    account.renew = function()
      local record = account.record
      if not (record and (record.expires_at or record.refresh_token) and next(account.watchers)) then return end
      if not account:refresh() then account:forget("the sign-in ended · sign in again") end
    end
    account.record = read(account)
    accounts[key] = account
  end
  account.opts = opts
  return account
end

return M
