local t = require("test")
local stub = require("oauth_stub")
local oauth = require("naive.oauth")

local resource = "https://mcp.example.com/mcp"

---Run a case in a synthetic world and remove its files even when it fails.
---@param name string
---@param body fun(world: OAuthWorld, app: TestApp)
---@param opts? {server?: string, issuer?: string}
local function case(name, body, opts)
  t.it(name, function(app)
    local world = stub.new(app, opts)
    local ok, problem = pcall(body, world, app)
    world.cleanup()
    if not ok then error(problem, 0) end
  end)
end

---@param world OAuthWorld
---@param opts? table
---@return Naive.OAuthAccount account, {count: integer} changes
local function account(world, opts)
  opts = opts or {}
  opts.name, opts.resource = opts.name or "docs", opts.resource or world.server
  local found, changes = oauth.account(opts), { count = 0 }
  found:watch(function() changes.count = changes.count + 1 end)
  return found, changes
end

---@param world OAuthWorld
---@param found Naive.OAuthAccount
---@param opts? {challenge?: string}
local function start(world, found, opts)
  world.opened = nil
  world.act(function() found:sign_in(opts) end)
end

---Nothing that a user or an agent reads may hold a token or a code.
---@param ... string
local function clean(...)
  for _, text in ipairs({ ... }) do
    for _, secret in ipairs({ "access%-%d", "refresh%-%d", "code%-%d", "s3cret" }) do
      assert(not text:find(secret), text)
    end
  end
end

t.describe("Random bytes and hashes", function()
  t.it("gives unpredictable bytes and the SHA-256 of any bytes", function()
    local function hex(data) return (data:gsub(".", function(char) return ("%02x"):format(char:byte()) end)) end
    t.eq("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", hex(naive.crypto.sha256("abc")))
    t.eq("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", hex(naive.crypto.sha256("")))
    t.eq(32, #naive.crypto.sha256(("\0\255"):rep(4096)))
    local first, second = naive.crypto.random(32), naive.crypto.random(32)
    t.eq({ 32, 32, 1, 4096 }, { #first, #second, #naive.crypto.random(1), #naive.crypto.random(4096) })
    assert(first ~= second)
    for _, count in ipairs({ 0, 4097, -1, "many" }) do assert(not pcall(naive.crypto.random, count), count) end
    assert(not pcall(naive.crypto.sha256, {}))
  end)
end)

t.describe("OAuth sign-in", function()
  case("signs in with the browser and keeps the tokens in a private file", function(world)
    local docs, changes = account(world)
    t.eq({ state = "signed_out" }, docs:status())
    t.eq(nil, docs:token())
    start(world, docs)

    -- It found the sign-in server from the service and registered itself.
    t.eq(1, #world.to("https://mcp.example.com/.well-known/oauth-protected-resource/mcp"))
    t.eq(1, #world.to("https://auth.example.com/.well-known/oauth-authorization-server"))
    t.eq({
      client_name = "Naive", redirect_uris = { "http://127.0.0.1:49153/callback" }, application_type = "native",
      grant_types = { "authorization_code", "refresh_token" }, response_types = { "code" },
      token_endpoint_auth_method = "none",
    }, world.registration)
    t.eq({ host = "127.0.0.1", port = 0 }, world.listener.address)
    for _, request in ipairs(world.requests) do t.eq(false, request.redirect) end

    local status, asked = docs:status(), world.asked()
    t.eq({ "signing_in", world.opened }, { status.state, status.url })
    assert(world.opened:find("^https://auth%.example%.com/authorize%?"), world.opened)
    local state, challenge = asked.state, asked.code_challenge
    asked.state, asked.code_challenge = nil, nil
    t.eq({
      response_type = "code", client_id = "client-1", redirect_uri = "http://127.0.0.1:49153/callback",
      code_challenge_method = "S256", resource = resource, scope = "read write",
    }, asked)
    t.eq({ 43, 43 }, { #state, #challenge })

    local page = world.approve()
    assert(page:find("^HTTP/1%.1 200 OK\r\n") and page:find("cache-control: no-store", 1, true), page)
    assert(page:find("received the answer for docs", 1, true), page)
    local grant = world.grants[1]
    t.eq(43, #grant.code_verifier)
    grant.code_verifier, grant.code = nil, nil
    t.eq({
      grant_type = "authorization_code", redirect_uri = "http://127.0.0.1:49153/callback", client_id = "client-1",
      resource = resource,
    }, grant)
    t.eq(nil, world.to("https://auth.example.com/token")[1].headers.authorization)

    status = docs:status()
    t.eq({ state = "signed_in", expires_at = world.clock + 3600, renewed_at = world.clock }, status)
    t.eq("access-1", docs:token())
    t.eq(true, world.listener.closed)
    assert(changes.count >= 3, changes.count)

    -- The file is for this user only and holds what the next start needs.
    local directory = naive.paths.data("oauth")
    local files = naive.fs.list(directory)
    t.eq(1, #files)
    t.eq("600", naive.fs.stat(naive.fs.join(directory, files[1].name)).mode)
    assert(world.saved():find('"access_token":"access-1"', 1, true) and world.saved():find("refresh-1", 1, true))
    package.loaded["naive.oauth"] = nil
    require("naive.oauth").now = oauth.now
    local again = require("naive.oauth").account({ name = "docs", resource = resource })
    t.eq({ "signed_in", "access-1" }, { again:status().state, again:token() })
    -- Another name or another address is another account.
    t.eq("signed_out", require("naive.oauth").account({ name = "other", resource = resource }):status().state)
    t.eq("signed_out", require("naive.oauth").account({ name = "docs", resource = resource .. "/v2" }):status().state)
  end)

  case("renews before the token ends and asks again when the server ends the sign-in", function(world)
    local docs, changes = account(world)
    start(world, docs)
    world.approve()
    -- Five minutes before the hour is over.
    t.eq(3300, world.next_timer())
    world.advance(3299)
    t.eq(1, #world.grants)
    world.advance(1)
    t.eq({ grant_type = "refresh_token", refresh_token = "refresh-1", client_id = "client-1", resource = resource },
      world.grants[2])
    t.eq({ "access-2", world.clock + 3600 }, { docs:token(), docs:status().expires_at })
    assert(world.saved():find("refresh-2", 1, true) and not world.saved():find("refresh-1", 1, true))

    -- An outage keeps the token and tries again in a minute.
    world.down = true
    local before = changes.count
    world.advance(3300)
    t.eq({ "access-2", "could not renew the sign-in" }, { docs:token(), docs:status().problem })
    t.eq({ 60, before + 1 }, { world.next_timer(), changes.count })
    world.down = nil
    world.advance(60)
    t.eq({ "access-3", nil }, { docs:token(), docs:status().problem })

    -- Asking twice at once sends one request.
    world.act(function()
      t.eq(true, docs:refresh())
      t.eq(5, #world.grants)
    end)
    t.eq("access-4", docs:token())

    -- The server ended the sign-in, so only the browser can start it again.
    world.refuse = "invalid_grant"
    world.act(function() docs:refresh() end)
    local status = docs:status()
    t.eq({ state = "signed_out", problem = "the sign-in ended · sign in again" }, status)
    t.eq(nil, docs:token())
    t.eq(false, docs:refresh())
    clean(status.problem)
    assert(not world.saved():find("access-", 1, true) and not world.saved():find("refresh-", 1, true), world.saved())
    -- The registration survives, so the next sign-in reuses it.
    world.refuse = nil
    start(world, docs)
    t.eq("client-1", world.asked().client_id)
    t.eq(1, #world.to("https://auth.example.com/register"))
  end)

  case("recovers after expiry without deleting the refresh grant", function(world)
    local docs = account(world)
    start(world, docs)
    world.approve()
    world.refuse = "temporarily_unavailable"
    world.advance(3601)
    t.eq(nil, docs:token())
    assert(world.saved():find("refresh-1", 1, true))
    world.refuse = nil
    world.advance(60)
    t.eq("access-2", docs:token())
  end)

  case("keeps a tenant audience through root discovery and a challenge", function(world)
    local well = "https://shared.example.com/.well-known/oauth-protected-resource"
    world.protected.resource = "https://shared.example.com/"
    world.routes[well], world.routes[well .. "/evil/mcp"] = world.routes[well .. "/evil/mcp"], nil
    local docs = account(world)
    for _, challenge in ipairs({ "", 'Bearer resource_metadata="' .. well .. '"' }) do
      start(world, docs, { challenge = challenge })
      t.eq(world.server, world.asked().resource)
      world.approve()
      t.eq(world.server, world.grants[#world.grants].resource)
      world.advance(3300)
      t.eq(world.server, world.grants[#world.grants].resource)
    end
  end, { server = "https://shared.example.com/evil/mcp" })

  for _, host in ipairs({ "10.0.0.5", "192.168.1.10:8443", "my_host.corp" }) do
    case("allows the configured resource host " .. host, function(world)
      local docs = account(world)
      start(world, docs)
      world.approve()
      t.eq("access-1", docs:token())
    end, { server = "https://" .. host .. "/mcp" })
  end

  case("allows an internal issuer only when explicitly configured", function(world)
    local docs = account(world)
    start(world, docs)
    t.eq(nil, world.opened)
    local pinned = account(world, { issuer = world.issuer })
    start(world, pinned)
    world.approve()
    world.advance(3300)
    t.eq("access-2", pinned:token())
  end, { issuer = "https://10.0.0.5" })

  local function another(world)
    package.loaded["naive.oauth"] = nil
    local other = require("naive.oauth")
    other.now = oauth.now
    return other.account({ name = "docs", resource = world.server })
  end

  case("waits beyond a request deadline without overwriting a competing renewal", function(world)
    local docs = account(world)
    start(world, docs)
    world.approve()
    local other, elapsed, sleep = another(world), 0, naive.sleep
    local lock = assert(naive.fs.lock(docs.file .. ".lock"))
    naive.sleep = function(ms) elapsed = elapsed + ms end
    world.act(function() other:refresh(true) end)
    naive.sleep = sleep
    lock:release()
    assert(elapsed > oauth.request_timeout, elapsed)
    assert(world.saved():find("refresh-1", 1, true))
    world.act(function() docs:refresh() end)
    t.eq("access-2", docs:token())
  end)

  case("a stale workspace cannot forget another workspace's renewal", function(world)
    local docs = account(world)
    start(world, docs)
    world.approve()
    local other = another(world)
    world.act(function() docs:refresh() other:forget() end)
    t.eq("access-2", other:token())
    assert(world.saved():find("refresh-2", 1, true))
  end)

  case("never requests remote metadata from a local or private literal", function(world)
    local docs = account(world)
    for _, host in ipairs({ "127.0.0.2", "127.1", "2130706433", "0.0.0.0", "[::ffff:127.0.0.1]",
        "localhost.", "10.0.0.1", "169.254.169.254", "172.16.1.2", "192.168.0.1", "0x7f000001",
        "0177.0.0.1", "[::]", "[fc00::1]", "[fe80::2]", "[::ffff:7f00:1]", "%31%32%37.1" }) do
      local url = "https://" .. host .. "/meta"
      start(world, docs, { challenge = 'Bearer resource_metadata="' .. url .. '"' })
      t.eq(0, #world.to(url), host)
      world.act(function() docs:cancel() end)
    end
  end)

  for _, during in ipairs({ "exchange", "renewal" }) do
    case("revokes tokens discarded during " .. during, function(world)
      local docs = account(world)
      world.meta.revocation_endpoint = world.issuer .. "/revoke"
      start(world, docs)
      if during == "renewal" then world.approve() end
      local grant = world.routes[world.meta.token_endpoint]
      world.routes[world.meta.token_endpoint] = function(request)
        local result = grant(request)
        if during == "renewal" then docs:sign_out() else docs:cancel() end
        return result
      end
      if during == "renewal" then world.act(function() docs:refresh() end) else world.approve() end
      local revoked = {}
      for _, request in ipairs(world.to(world.meta.revocation_endpoint)) do revoked[request.form.token] = true end
      local id = during == "exchange" and "1" or "2"
      assert(revoked["access-" .. id] and revoked["refresh-" .. id])
      t.eq(nil, docs:token())
    end)
  end

  case("ignores damaged registration data and lets sign-out clear it", function(world)
    local docs = account(world)
    start(world, docs)
    world.approve()
    local record = naive.json.decode(naive.fs.read(docs.file))
    record.client.redirect = 42
    assert(naive.fs.write(docs.file, naive.json.encode(record)))
    local other = another(world)
    start(world, other)
    t.eq("signing_in", other:status().state)
    world.act(function() other:sign_out() end)
    t.eq(nil, naive.fs.read(docs.file))
  end)

  case("discovers a configured issuer without protected resource metadata", function(world)
    world.routes["https://mcp.example.com/.well-known/oauth-protected-resource/mcp"] = nil
    local docs = account(world, { issuer = world.issuer })
    start(world, docs)
    t.eq(world.server, world.asked().resource)
    world.approve()
    t.eq("signed_in", docs:status().state)
  end)

  case("adopts a token that another workspace renewed", function(world)
    local docs = account(world)
    start(world, docs)
    world.approve()
    -- The other workspace is another copy of the module on the same files.
    package.loaded["naive.oauth"] = nil
    local other = require("naive.oauth")
    other.now = oauth.now
    local theirs = other.account({ name = "docs", resource = resource })
    world.act(function() theirs:refresh() end)
    t.eq({ "access-2", "access-1" }, { theirs:token(), docs:token() })
    -- Renewing here reads the file first and sends nothing.
    world.act(function() docs:refresh() end)
    t.eq({ "access-2", 2 }, { docs:token(), #world.grants })
    -- So does a look before the next turn.
    world.act(function() theirs:refresh() end)
    docs:reload()
    t.eq("access-3", docs:token())
    world.act(function() theirs:sign_out() end)
    docs:reload()
    t.eq("signed_out", docs:status().state)
  end)

  case("answers a wrong state and keeps waiting for the right one", function(world)
    local docs = account(world)
    start(world, docs)
    local asked = world.asked()
    for _, target in ipairs({
      "/callback?code=stolen&state=" .. ("A"):rep(43), "/callback?code=stolen", "/callback",
      "/callback?state=" .. asked.state:sub(1, 42) .. "&code=stolen",
    }) do
      local page = world.visit(target)
      assert(page:find("^HTTP/1%.1 400 ") and page:find("did not start this sign-in", 1, true), page)
    end
    assert(world.visit("/"):find("^HTTP/1%.1 404 "))
    assert(world.visit("/callback/other?state=" .. asked.state):find("^HTTP/1%.1 404 "))
    t.eq({ "signing_in", 0, nil }, { docs:status().state, #world.grants, world.listener.closed })
    world.approve()
    t.eq({ "signed_in", 1 }, { docs:status().state, #world.grants })
    -- The address works once.
    assert(world.listener.closed)
  end)

  case("believes an answer only from the sign-in server that it asked", function(world)
    local docs = account(world)
    start(world, docs)
    local page = world.approve("iss=https%3A%2F%2Fevil.example")
    assert(page:find("did not finish", 1, true), page)
    t.eq({ state = "signed_out", problem = "the answer came from another sign-in server" }, docs:status())
    t.eq(0, #world.grants)
    -- An error from elsewhere is not shown either.
    start(world, docs)
    world.approve("iss=https%3A%2F%2Fevil.example&error=access_denied")
    t.eq("the answer came from another sign-in server", docs:status().problem)
    -- A server that promises to name itself has to.
    world.meta.authorization_response_iss_parameter_supported = true
    start(world, docs)
    world.approve()
    t.eq({ "the answer came from another sign-in server", 0 }, { docs:status().problem, #world.grants })
    start(world, docs)
    world.approve("iss=https%3A%2F%2Fauth.example.com")
    t.eq({ "signed_in", 1 }, { docs:status().state, #world.grants })
  end)

  case("reports a declined consent and other refusals in its own words", function(world)
    local docs = account(world)
    start(world, docs)
    local page = world.approve("error=access_denied&error_description=s3cret+detail")
    assert(page:find("^HTTP/1%.1 200 ") and page:find("did not finish", 1, true), page)
    clean(page)
    t.eq({ state = "signed_out", problem = "the sign-in was declined" }, docs:status())
    t.eq({ 0, true }, { #world.grants, world.listener.closed })

    start(world, docs)
    world.approve("error=server_error")
    t.eq("the sign-in server refused (server_error)", docs:status().problem)
    start(world, docs)
    world.approve("error=%3Cb%3Es3cret")
    t.eq("the sign-in server refused", docs:status().problem)

    -- The token endpoint may repeat the code in its description.
    world.refuse = "invalid_client"
    start(world, docs)
    world.approve()
    t.eq("the sign-in server refused the answer (invalid_client)", docs:status().problem)
    clean(docs:status().problem)
    world.refuse = nil
    world.down = true
    start(world, docs)
    world.approve()
    t.eq({ state = "signed_out", problem = "the sign-in server did not issue a token" }, docs:status())
    assert(not world.saved():find("access_token", 1, true), world.saved())
  end)

  case("keeps request exceptions and malformed bearer values out of errors", function(world)
    local docs = account(world)
    world.routes[world.meta.token_endpoint] = function() error({ problem = "s3cret access-1 refresh-1" }) end
    start(world, docs)
    world.approve()
    t.eq("the sign-in failed", docs:status().problem)
    world.routes[world.meta.token_endpoint] = function()
      return { status = 200, body = naive.json.encode({ access_token = "access-1\r\nX-Test: s3cret", token_type = "Bearer" }) }
    end
    start(world, docs)
    world.approve()
    t.eq("signed_out", docs:status().state)
    clean(docs:status().problem, world.saved())
  end)

  case("expires a token without a refresh grant", function(world)
    local docs = account(world)
    world.routes[world.meta.token_endpoint] = function()
      return { status = 200, body = naive.json.encode({ access_token = "access-1", expires_in = 10, token_type = "Bearer" }) }
    end
    start(world, docs)
    world.approve()
    t.eq("access-1", docs:token())
    world.advance(10)
    t.eq(nil, docs:token())
    t.eq("signed_out", docs:status().state)
    clean(world.saved())
  end)

  case("needs a client ID where the server registers none", function(world)
    world.meta.registration_endpoint = nil
    local docs = account(world)
    start(world, docs)
    t.eq({ state = "signed_out", problem = "its sign-in server does not register clients · set a client_id" },
      docs:status())
    t.eq({ nil, true }, { world.opened, world.listener.closed })

    -- A client that the user registered signs in without asking the server.
    local app = account(world, {
      name = "app", client_id = "my-app", client_secret = "s3cret", issuer = world.issuer, port = 8976,
    })
    start(world, app)
    t.eq({ host = "127.0.0.1", port = 8976 }, world.listener.address)
    t.eq({ "my-app", "http://127.0.0.1:8976/callback" }, { world.asked().client_id, world.asked().redirect_uri })
    world.approve()
    t.eq("signed_in", app:status().state)
    t.eq(0, #world.to("https://auth.example.com/register"))
    -- The secret goes in the header, and the file does not keep it.
    local sent = world.to("https://auth.example.com/token")[1]
    t.eq("Basic bXktYXBwOnMzY3JldA==", sent.headers.authorization)
    t.eq({ nil, "my-app" }, { sent.form.client_secret, sent.form.client_id })
    assert(not world.saved():find("s3cret", 1, true), world.saved())
    world.advance(3300)
    t.eq("Basic bXktYXBwOnMzY3JldA==", world.to("https://auth.example.com/token")[2].headers.authorization)
    t.eq("access-2", app:token())

    -- A server that only reads the body gets the secret there.
    world.meta.token_endpoint_auth_methods_supported = { "client_secret_post" }
    local posted = account(world, {
      name = "posted", client_id = "my-app", client_secret = "s3cret", issuer = world.issuer,
    })
    start(world, posted)
    world.approve()
    sent = world.to("https://auth.example.com/token")[3]
    t.eq({ nil, "s3cret" }, { sent.headers.authorization, sent.form.client_secret })

    -- A published document is the client where the server reads them.
    world.meta.client_id_metadata_document_supported = true
    oauth.client_document = "https://naive.example/oauth/client.json"
    local published = account(world, { name = "published" })
    start(world, published)
    t.eq("https://naive.example/oauth/client.json", world.asked().client_id)
    oauth.client_document = nil
  end)

  case("sends a client secret only to a sign-in server that the user trusts", function(world)
    local docs = account(world, { client_id = "my-app", client_secret = "s3cret" })
    start(world, docs)
    t.eq("its sign-in server is on another host · set issuer to trust it with the client secret", docs:status().problem)
    t.eq(nil, world.opened)
    local pinned = account(world, { name = "pinned", client_id = "my-app", client_secret = "s3cret", issuer = world.issuer })
    start(world, pinned)
    world.approve()
    t.eq("signed_in", pinned:status().state)
    -- The service now names another server, which never receives the secret.
    world.protected.authorization_servers = { "https://other.example" }
    world.act(function() pinned:forget() end)
    start(world, pinned)
    t.eq("it names another sign-in server than the one you set", pinned:status().problem)
    t.eq(0, #world.to("https://other.example/.well-known/oauth-authorization-server"))
    -- Without a secret, the client still belongs to the server that it signed in with.
    local plain = account(world, { name = "plain", client_id = "my-app" })
    world.protected.authorization_servers = { world.issuer }
    start(world, plain)
    world.approve()
    world.act(function() plain:forget() end)
    world.protected.authorization_servers = { "https://other.example" }
    world.routes["https://other.example/.well-known/oauth-authorization-server"] = function()
      local meta = {}
      for key, value in pairs(world.meta) do meta[key] = type(value) == "string" and value:gsub("auth%.example%.com", "other.example") or value end
      return { status = 200, headers = {}, body = naive.json.encode(meta) }
    end
    start(world, plain)
    t.eq("its sign-in server changed · sign out to accept the new one", plain:status().problem)
  end, { issuer = "https://auth.example.com" })

  case("refuses metadata that describes another server or an unprotected sign-in", function(world)
    local docs = account(world)
    local function problem(change, undo)
      change()
      start(world, docs)
      local status = docs:status()
      undo()
      t.eq({ "signed_out", nil }, { status.state, world.opened })
      return status.problem
    end
    local protected, meta = world.protected, world.meta
    local function with(target, key, value)
      local before = target[key]
      return problem(function() target[key] = value end, function() target[key] = before end)
    end
    t.eq("its sign-in details describe another server", with(protected, "resource", "https://other.example/mcp"))
    t.eq("its sign-in details describe another server", with(protected, "resource", "https://mcp.example.com/mcp/v2"))
    t.eq("its sign-in details describe another server", with(protected, "resource", "https://mcp.example.com/m"))
    t.eq("its sign-in details describe another server", with(protected, "resource", "http://mcp.example.com/mcp"))
    t.eq("its sign-in details describe another server", with(protected, "resource", nil))
    t.eq("its sign-in details describe another server", with(protected, "authorization_servers", {}))
    t.eq("its sign-in server does not use HTTPS", with(protected, "authorization_servers", { "http://auth.example.com" }))
    t.eq("its sign-in server does not use HTTPS", with(protected, "authorization_servers", { "http://127.0.0.1:9000" }))
    t.eq("its sign-in server does not use HTTPS",
      with(protected, "authorization_servers", { "https://user:pass@auth.example.com" }))
    t.eq("its sign-in server could not be read", with(meta, "issuer", "https://auth.example.com/"))
    t.eq("its sign-in server could not be read", with(meta, "issuer", "https://honest.example"))
    t.eq("its sign-in server does not use HTTPS", with(meta, "token_endpoint", "http://auth.example.com/token"))
    t.eq("its sign-in server does not use HTTPS", with(meta, "token_endpoint", "http://localhost:9000/token"))
    t.eq("its sign-in server does not use HTTPS", with(meta, "authorization_endpoint", nil))
    t.eq("its sign-in server does not protect the sign-in with PKCE", with(meta, "code_challenge_methods_supported", nil))
    t.eq("its sign-in server does not protect the sign-in with PKCE",
      with(meta, "code_challenge_methods_supported", { "plain" }))
    -- A page that is not JSON, or that redirects, is no metadata.
    local well = "https://mcp.example.com/.well-known/oauth-protected-resource/mcp"
    local route = world.routes[well]
    world.routes[well] = function() return { status = 302, headers = { location = "https://evil.example" }, body = "" } end
    t.eq("it offers no sign-in that Naive can use", problem(function() end, function() world.routes[well] = route end))
    t.eq(0, #world.to("https://evil.example"))
    t.eq(0, world.listeners)

    -- The root document may describe the root.
    world.routes[well] = nil
    world.routes["https://mcp.example.com/.well-known/oauth-protected-resource"] = route
    protected.resource = "https://mcp.example.com"
    start(world, docs)
    t.eq(world.server, world.asked().resource)
    world.approve()
    t.eq(world.server, world.grants[1].resource)
  end)

  case("follows the challenge of the service and asks for what it names", function(world)
    -- Its metadata is only where the challenge says, and its issuer has a path.
    world.routes["https://mcp.example.com/.well-known/oauth-protected-resource/mcp"] = nil
    world.routes["https://auth.example.com/.well-known/oauth-authorization-server/tenant"] = nil
    world.routes["https://mcp.example.com/meta"] = function()
      return { status = 200, headers = {}, body = naive.json.encode(world.protected) }
    end
    world.routes["https://auth.example.com/tenant/.well-known/openid-configuration"] = function()
      return { status = 200, headers = {}, body = naive.json.encode(world.meta) }
    end
    world.meta.scopes_supported = { "read", "offline_access" }
    local docs = account(world)
    start(world, docs, {
      challenge = 'Bearer error="invalid_token", resource_metadata="https://mcp.example.com/meta", scope="files:read"',
    })
    local order = {}
    for i, request in ipairs(world.requests) do order[i] = request.url end
    t.eq({
      "https://mcp.example.com/meta",
      "https://auth.example.com/.well-known/oauth-authorization-server/tenant",
      "https://auth.example.com/.well-known/openid-configuration/tenant",
      "https://auth.example.com/tenant/.well-known/openid-configuration",
      "https://auth.example.com/tenant/register",
    }, order)
    t.eq("files:read offline_access", world.asked().scope)
    world.approve()
    -- More access later keeps what was granted before.
    world.act(function() docs:forget() end)
    start(world, docs, {
      challenge = 'Bearer error="insufficient_scope", scope="files:write files:read", '
        .. 'resource_metadata="https://mcp.example.com/meta"',
    })
    t.eq("files:write files:read offline_access", world.asked().scope)
    world.act(function() docs:cancel() end)

    -- Without a challenge it asks the service, which answers with one.
    world.routes[world.server] = function()
      return { status = 401, headers = { ["www-authenticate"] = 'Bearer resource_metadata="https://mcp.example.com/meta"' }, body = "" }
    end
    start(world, docs)
    t.eq("read", world.asked().scope:match("^read"))
    -- The current challenge is authoritative even with a configured default.
    local fixed = account(world, { name = "fixed", scopes = { "admin" } })
    start(world, fixed, { challenge = 'Bearer resource_metadata="https://mcp.example.com/meta", scope="files:read"' })
    t.eq("files:read offline_access", world.asked().scope)
    t.eq({ resource_metadata = "https://x.dev/m", scope = "a b", error = "invalid_token", realm = "x" },
      oauth.challenge('Bearer realm=x, error="invalid_token",scope="a b", Resource_Metadata="https://x.dev/m"'))
    t.eq({}, oauth.challenge(nil))
  end, { issuer = "https://auth.example.com/tenant" })

  case("stops when the browser never comes back, when cancelled and when signed out", function(world)
    local docs = account(world)
    start(world, docs)
    world.advance(299)
    t.eq("signing_in", docs:status().state)
    world.advance(1)
    t.eq({ state = "signed_out", problem = "the sign-in took too long · start again" }, docs:status())
    t.eq(true, world.listener.closed)
    local asked = world.asked()
    assert(world.visit("/callback?code=late&state=" .. asked.state):find("^HTTP/1%.1 400 "))
    t.eq(0, #world.grants)

    start(world, docs)
    -- A second start while one runs changes nothing.
    start(world, docs)
    t.eq(2, world.listeners)
    world.act(function() docs:cancel() end)
    t.eq({ { state = "signed_out" }, true }, { docs:status(), world.listener.closed })

    -- Signing out tells the server and removes the file.
    world.meta.revocation_endpoint = "https://auth.example.com/revoke"
    start(world, docs)
    world.approve()
    world.act(function() docs:sign_out() end)
    t.eq({ { state = "signed_out" }, "" }, { docs:status(), world.saved() })
    t.eq({ token = "refresh-1", client_id = "client-1" }, world.to("https://auth.example.com/revoke")[1].form)
    -- Signing out while the browser is open ends that sign-in too.
    start(world, docs)
    local pending = world.asked()
    world.act(function() docs:sign_out() end)
    assert(world.visit("/callback?code=late&state=" .. pending.state):find("^HTTP/1%.1 400 "))
    t.eq({ "signed_out", nil }, { docs:status().state, docs:token() })
  end)

  case("listens again on the port of its registration, or on another when it is taken", function(world)
    local docs = account(world)
    start(world, docs)
    world.approve()
    world.act(function() docs:forget() end)
    start(world, docs)
    t.eq({ 49153, "client-1" }, { world.listener.address.port, world.asked().client_id })
    world.act(function() docs:cancel() end)
    -- Another program has the port, so the client is registered for a new one.
    world.busy = 49153
    start(world, docs)
    t.eq({ "http://127.0.0.1:49156/callback", "client-2" }, { world.asked().redirect_uri, world.asked().client_id })
    world.act(function() docs:cancel() end)
    -- A port from the configuration has no second choice.
    world.busy = 8976
    local fixed = account(world, { name = "fixed", port = 8976 })
    start(world, fixed)
    t.eq("could not listen for the browser", fixed:status().problem)
  end)

  case("accepts plain HTTP only for a service on this machine", function(world)
    local docs = account(world)
    start(world, docs)
    t.eq("http://127.0.0.1:9000/authorize", world.opened:match("^[^?]+"))
    world.approve()
    t.eq("signed_in", docs:status().state)
  end, { server = "http://localhost:3000/mcp", issuer = "http://127.0.0.1:9000" })

  t.it("names the option that is wrong", function()
    local function problem(opts) return select(2, pcall(oauth.account, opts)):gsub("^.-:%d+: ", "") end
    t.eq("expected a name", problem({ resource = resource }))
    t.eq("resource must be an HTTPS address, or HTTP on this machine", problem({ name = "docs", resource = "http://x.dev" }))
    t.eq("resource must be an HTTPS address, or HTTP on this machine",
      problem({ name = "docs", resource = "https://user:pass@x.dev" }))
    t.eq("client_secret needs a client_id", problem({ name = "docs", resource = resource, client_secret = "x" }))
    t.eq("scopes must be a list of text", problem({ name = "docs", resource = resource, scopes = { "a b" } }))
    t.eq("port must be a number from 1 to 65535", problem({ name = "docs", resource = resource, port = 0 }))
    t.eq("issuer must be text", problem({ name = "docs", resource = resource, issuer = 5 }))
  end)
end)
