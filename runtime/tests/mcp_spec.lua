local t = require("test")
local stub = require("oauth_stub")

local function context(app, path)
  app:open(path)
  return naive.tools.context(app:current())
end

---Stand in for the relay of the host, which previews and specs do not have.
---A plugin can replace `naive.net.relay` the same way.
---@param refused? table<string, string> Reasons to open none, by address.
local function relays(refused)
  local opened = {}
  naive.net.relay = function(spec)
    if refused and refused[spec.url] then
      return nil, refused[spec.url]
    end
    local id = #opened + 1
    local relay = { url = "http://127.0.0.1:4000/" .. id, token = "token" .. id, spec = spec, generation = 0 }
    function relay.set(self, changed)
      if self.closed then
        return false, "The relay is closed"
      end
      changed.on_result, changed.on_close = self.spec.on_result, self.spec.on_close
      if not pcall(t.eq, self.spec, changed) then
        self.generation = self.generation + 1
      end
      self.spec = changed
      return true
    end
    function relay.close(self)
      self.closed = true
    end
    opened[id] = relay
    return relay
  end
  return opened
end

t.describe("MCP servers", function()
  t.it("resolves the servers of each session", function(app)
    t.eq(nil, naive.mcp.resolve(context(app, "/work/shop")))
    naive.mcp.add("docs", { url = "https://example.com/mcp", headers = {} })
    naive.mcp.add("browser", { command = "old" })
    naive.mcp.add("database", function(ctx)
      if ctx.project == "shop" then
        return { command = "db-mcp", args = { "--root", ctx.root }, env = { DATABASE_URL = "postgres://shop" } }
      end
    end)
    naive.mcp.add("browser", { command = "npx", args = { "@playwright/mcp@latest" }, env = {} })
    t.eq({ "docs", "browser", "database" }, naive.mcp.list())
    local _, _, servers = naive.tools.describe(app:current())
    t.eq({
      docs = { url = "https://example.com/mcp" },
      browser = { command = "npx", args = { "@playwright/mcp@latest" } },
      database = { command = "db-mcp", args = { "--root", "/work/shop" }, env = { DATABASE_URL = "postgres://shop" } },
    }, servers)
    naive.mcp.remove("docs")
    naive.g.mcp = false
    t.eq(
      { browser = { command = "npx", args = { "@playwright/mcp@latest" } } },
      naive.mcp.resolve(context(app, "/work/blog"))
    )
    naive.mcp.clear()
    t.eq({}, naive.mcp.list())
  end)

  t.it("names the server and the field to fix", function(app)
    local function problem(name, spec)
      local ok, message = pcall(naive.mcp.add, name, spec)
      assert(not ok, name)
      return message
    end
    t.eq("MCP server docs · unknown field cmd", problem("docs", { cmd = "x" }))
    t.eq("MCP server docs · set command or url", problem("docs", {}))
    t.eq("MCP server docs · set either url or command", problem("docs", { url = "https://x.dev", command = "x" }))
    t.eq("MCP server docs · url must start with http:// or https://", problem("docs", { url = "x.dev/mcp" }))
    t.eq("MCP server docs · headers need a url", problem("docs", { command = "x", headers = { A = "b" } }))
    t.eq("MCP server docs · args must be a list of text", problem("docs", { command = "x", args = { 1 } }))
    t.eq("MCP server docs · args must be a list of text", problem("docs", { command = "x", args = { a = "b" } }))
    for _, args in ipairs { { "a", nil, "c", "d" }, { [2] = "b" }, { nil, "b" }, { "a", [1.5] = "b" } } do
      t.eq("MCP server docs · args must be a list of text", problem("docs", { command = "x", args = args }))
    end
    t.eq("MCP server docs · env must map names to text", problem("docs", { command = "x", env = { PORT = 80 } }))
    t.eq("MCP server docs · relay must be true or false", problem("docs", { url = "https://x.dev", relay = "yes" }))
    t.eq("MCP server docs · relay needs a url", problem("docs", { command = "x", relay = false }))
    t.eq("MCP server docs · oauth needs a url", problem("docs", { command = "x", oauth = true }))
    t.eq("MCP server docs · oauth must be true or a table", problem("docs", { url = "https://x.dev", oauth = "yes" }))
    t.eq(
      "MCP server docs · oauth needs the relay",
      problem("docs", { url = "https://x.dev", oauth = true, relay = false })
    )
    t.eq(
      "MCP server docs · oauth sets Authorization, so leave it out of headers",
      problem("docs", { url = "https://x.dev", oauth = true, headers = { authorization = "Bearer mine" } })
    )
    t.eq(
      "MCP server docs · unknown field oauth.secret",
      problem("docs", { url = "https://x.dev", oauth = { secret = "x" } })
    )
    t.eq(
      "MCP server docs · oauth · client_secret needs a client_id",
      problem("docs", { url = "https://x.dev", oauth = { client_secret = "x" } })
    )
    t.eq(
      "MCP server docs · oauth · resource must be an HTTPS address, or HTTP on this machine",
      problem("docs", { url = "http://x.dev", oauth = true })
    )
    assert(problem("naive", { command = "x" }):find("built-in server", 1, true))
    for _, name in ipairs { "naive__docs", "my__docs", "docs___x" } do
      assert(problem(name, { command = "x" }):find("without __", 1, true))
    end
    assert(problem("naive_docs", { command = "x" }):find("prefix of the built-in server", 1, true))
    for _, name in ipairs { "app_", "_app", "_" } do
      t.eq(
        "expected a server name that does not start or end with _",
        (problem(name, { command = "x" }):gsub("^.-:%d+: ", ""))
      )
    end
    assert(problem("my.docs", { command = "x" }):find("letters, digits", 1, true))
    naive.mcp.add("late", function()
      return { command = "x", args = "y" }
    end)
    local ok, message = pcall(naive.mcp.resolve, context(app, "/one"))
    t.eq(false, ok)
    t.eq("MCP server late · args must be a list of text", message)
  end)

  t.it("names invalid server fields in the inspector", function(app)
    naive.mcp.add("docs", function()
      return { ulr = "https://example.test/mcp" }
    end)
    app:open("/work/shop")
    app:feed(":")
    app:filter("mcp")
    app:feed("<CR>")
    t.eq("MCP server docs · unknown field ulr", app:notice())
    naive.mcp.add("docs", function()
      error("private callback details")
    end)
    app:feed(":")
    app:filter("mcp")
    app:feed("<CR>")
    t.eq("Could not resolve MCP servers", app:notice())
  end)

  t.it("shows servers in the inspector without their private values", function(app)
    naive.mcp.add(
      "database",
      { command = "db-mcp", args = { "--read-only" }, env = { DATABASE_URL = "postgres://secret" } }
    )
    naive.mcp.add("docs", { url = "https://example.com/mcp", headers = { Authorization = "Bearer secret" } })
    naive.mcp.add("elsewhere", function(ctx)
      if ctx.project == "other" then
        return { command = "x" }
      end
    end)
    app:open("/work/shop")
    app:feed(":")
    app:filter("mcp")
    app:feed("<CR>")
    local dialog = app:dialog()
    local text = table.concat(dialog.rows, "\n") .. table.concat(dialog.preview, "\n")
    assert(text:find("database%s+db%-mcp %-%-read%-only"), text)
    assert(text:find("docs%s+not used yet · https://example.com"), text)
    assert(text:find("Environment · DATABASE_URL", 1, true), text)
    assert(not text:find("secret", 1, true) and not text:find("elsewhere", 1, true), text)
  end)

  t.it("sends a server with headers through a relay and keeps the headers in Naive", function(app)
    local opened = relays()
    naive.mcp.add("docs", { url = "https://example.com/mcp", headers = { Authorization = "Bearer secret" } })
    naive.mcp.add("open", { url = "https://example.com/open" })
    naive.mcp.add("direct", { url = "https://example.com/direct", headers = { ["X-Key"] = "mine" }, relay = false })
    naive.mcp.add("watched", { url = "https://example.com/watched", relay = true })
    naive.mcp.add("local", { command = "db-mcp" })
    local ctx = context(app, "/work/shop")
    local written = naive.mcp.resolve(ctx)
    t.eq({ url = "https://example.com/mcp", headers = { Authorization = "Bearer secret" }, relay = true }, written.docs)
    t.eq({ url = "https://example.com/direct", headers = { ["X-Key"] = "mine" } }, written.direct)
    t.eq({}, opened)

    local _, _, servers = naive.tools.describe(app:current())
    t.eq(2, #opened)
    local by_url = {}
    for _, relay in ipairs(opened) do
      by_url[relay.spec.url] = relay
    end
    local docs, watched = by_url["https://example.com/mcp"], by_url["https://example.com/watched"]
    t.eq({
      docs = { url = docs.url, headers = { Authorization = "Bearer " .. docs.token } },
      watched = { url = watched.url, headers = { Authorization = "Bearer " .. watched.token } },
      open = { url = "https://example.com/open" },
      direct = { url = "https://example.com/direct", headers = { ["X-Key"] = "mine" } },
      ["local"] = { command = "db-mcp" },
    }, servers)
    t.eq({ Authorization = "Bearer secret" }, docs.spec.headers)
    t.eq(nil, watched.spec.headers)
    t.eq(ctx.session, docs.spec.session)
    t.eq({ "GET", "POST", "DELETE" }, docs.spec.methods)
    t.eq(nil, docs.spec.paths)
    t.eq({ "accept", "content-type", "last-event-id", "mcp-*" }, docs.spec.forward)
    t.eq({ "mcp-session-id" }, docs.spec.claim)
    t.eq(8 * 1024 * 1024, docs.spec.max_bytes)

    naive.mcp.add("docs", { url = "https://example.com/mcp", headers = { Authorization = "Bearer rotated" } })
    local _, _, again = naive.tools.describe(app:current())
    t.eq(servers.docs, again.docs)
    t.eq(2, #opened)
    t.eq({ 1, "Bearer rotated" }, { docs.generation, docs.spec.headers.Authorization })
  end)

  t.it("starts over when the address of a server changes", function(app)
    local opened = relays()
    local function use(url)
      naive.mcp.add("docs", { url = url, headers = { Authorization = "Bearer secret" } })
      return select(3, naive.tools.describe(app:current())).docs
    end
    app:open("/work/shop")
    local session = app:current().id
    local first = use("https://example.com/v1")
    opened[1].spec.on_result { method = "POST", status = 200 }
    t.eq(true, naive.mcp.status(session).docs.ok)

    local second = use("https://example.com/v2")
    t.eq({ 2, true, nil }, { #opened, opened[1].closed, opened[2].closed })
    assert(first.url ~= second.url and first.headers.Authorization ~= second.headers.Authorization)
    t.eq({ docs = {} }, naive.mcp.status(session))
    opened[1].spec.on_result { method = "POST", status = 200 }
    opened[1].spec.on_close()
    t.eq({ docs = {} }, naive.mcp.status(session))
    t.eq(second, use("https://example.com/v2"))
  end)

  t.it("closes what it should even if another server fails", function(app)
    local refused = {}
    local opened = relays(refused)
    local function add(name, url)
      naive.mcp.add(name, { url = url or "https://example.com/" .. name, headers = { ["X-Key"] = "k" } })
    end
    local function live()
      local urls = {}
      for _, relay in ipairs(opened) do
        if not relay.closed then
          urls[#urls + 1] = relay.spec.url:match("[^/]+$")
        end
      end
      table.sort(urls)
      return urls
    end
    local function fails(reason)
      local ok, message = pcall(naive.tools.describe, app:current())
      t.eq(false, ok)
      assert(tostring(message):find(reason, 1, true), message)
    end
    app:open("/work/shop")
    local session = app:current().id
    add("kept")
    add("removed")
    add("moved")
    naive.tools.describe(app:current())
    t.eq({ "kept", "moved", "removed" }, live())

    naive.mcp.remove("removed")
    add("moved", "https://example.com/elsewhere")
    add("before")
    add("broken")
    add("after")
    refused["https://example.com/broken"] = "no more ports"
    fails("MCP server broken · could not open its relay · no more ports")
    t.eq({ "kept" }, live())
    t.eq({ kept = {} }, naive.mcp.status(session))

    add("removed")
    refused["https://example.com/broken"] = nil
    naive.tools.describe(app:current())
    t.eq({ "after", "before", "broken", "elsewhere", "kept", "removed" }, live())
    naive.mcp.remove("removed")
    naive.mcp.add("before", function()
      error("no token yet", 0)
    end)
    fails("no token yet")
    t.eq({ "after", "before", "broken", "elsewhere", "kept" }, live())
    naive.mcp.remove("after")
    add("before")
    add("another")
    local open = naive.net.relay
    naive.net.relay = function()
      error("out of memory", 0)
    end
    fails("out of memory")
    t.eq({ "before", "broken", "elsewhere", "kept" }, live())

    naive.net.relay = open
    local count = #opened
    local _, _, servers = naive.tools.describe(app:current())
    t.eq(count + 1, #opened)
    t.eq(opened[1].spec.url, "https://example.com/kept")
    t.eq(opened[1].url, servers.kept.url)
  end)

  t.it("never returns the real headers when the servers change while it reads them", function(app)
    local opened = relays()
    local function server(name)
      return { url = "https://example.com/" .. name, headers = { Authorization = "Bearer secret-" .. name } }
    end
    local changes = {
      ["removes itself"] = function()
        naive.mcp.remove("once")
      end,
      ["removes an earlier one"] = function()
        naive.mcp.remove("first")
      end,
      ["removes a later one"] = function()
        naive.mcp.remove("last")
      end,
      ["removes all of them"] = function()
        naive.mcp.clear()
      end,
      ["adds and replaces some"] = function()
        naive.mcp.add("extra", server("extra"))
        naive.mcp.add("last", server("replaced"))
      end,
    }
    app:open("/work/shop")
    for name, change in pairs(changes) do
      naive.mcp.clear()
      naive.tools.describe(app:current())
      naive.mcp.add("first", server("first"))
      naive.mcp.add("once", function()
        change()
        return server("once")
      end)
      naive.mcp.add("last", server("last"))
      local before = #opened
      local _, _, servers = naive.tools.describe(app:current())
      local got = {}
      for key, spec in pairs(servers) do
        got[#got + 1] = key
        assert(
          spec.url:find("^http://127%.0%.0%.1") and not spec.headers.Authorization:find("secret", 1, true),
          name .. " · " .. key .. " · " .. spec.url
        )
      end
      table.sort(got)
      t.eq({ "first", "last", "once" }, got)
      local urls = {}
      for i = before + 1, #opened do
        urls[#urls + 1] = opened[i].spec.url:match("[^/]+$")
      end
      t.eq({ "first", "once", "last" }, urls)
    end
  end)

  t.it("closes the relays of removed servers even if the instructions fail", function(app)
    local opened = relays()
    local function add(name)
      naive.mcp.add(name, { url = "https://example.com/" .. name, headers = { ["X-Key"] = "k" } })
    end
    app:open("/work/shop")
    local session = app:current()
    add("kept")
    add("removed")
    naive.tools.describe(session)
    naive.mcp.remove("removed")
    add("new")
    naive.instructions.add("broken", function()
      error("no rules today", 0)
    end)
    local ok, message = pcall(naive.tools.describe, session)
    t.eq({ false, "no rules today" }, { ok, message })
    t.eq({ 2, nil, true }, { #opened, opened[1].closed, opened[2].closed })
    t.eq({ kept = {} }, naive.mcp.status(session.id))

    naive.mcp.remove("new")
    naive.mcp.add("wrong", function()
      error("no token yet", 0)
    end)
    naive.instructions.add("broken", function()
      naive.mcp.remove("kept")
      error("no rules today", 0)
    end)
    ok, message = pcall(naive.tools.describe, session)
    t.eq({ false, "no rules today" }, { ok, message })
    t.eq({ 2, true }, { #opened, opened[1].closed })
    t.eq({}, naive.mcp.status(session.id))
  end)

  t.it("keeps a relay that works when its new headers are wrong", function(app)
    local refused = {}
    local opened = relays(refused)
    local function use(value)
      naive.mcp.add("docs", { url = "https://example.com/docs", headers = { Authorization = value } })
      return pcall(naive.tools.describe, app:current())
    end
    app:open("/work/shop")
    use("Bearer first")
    local set = opened[1].set
    opened[1].set = function()
      return false, "Invalid header Authorization"
    end
    refused["https://example.com/docs"] = "Invalid header Authorization"
    local ok, message = use("Bearer\nwrong")
    t.eq({ false, "MCP server docs · could not open its relay · Invalid header Authorization" }, { ok, message })
    t.eq({ 1, nil }, { #opened, opened[1].closed })
    opened[1].set, refused["https://example.com/docs"] = set, nil
    local _, _, _, servers = use("Bearer second")
    t.eq({ 1, opened[1].url }, { #opened, servers.docs.url })
  end)

  t.it("keeps the last answer when the caller cancels a request", function(app)
    local opened = relays()
    naive.mcp.add("docs", { url = "https://example.com/docs", headers = { Authorization = "Bearer secret" } })
    local ctx = context(app, "/work/shop")
    naive.mcp.prepare(ctx)
    local answer = opened[1].spec.on_result
    answer { method = "POST", status = 200 }
    local healthy = naive.mcp.status(ctx.session)
    t.eq(true, healthy.docs.ok)
    for _, method in ipairs { "POST", "GET" } do
      answer { method = method, cancelled = true, error = "The caller disconnected" }
      t.eq(healthy, naive.mcp.status(ctx.session))
    end
  end)

  t.it("forgets the last answer when it missed some", function(app)
    local opened = relays()
    naive.mcp.add("docs", { url = "https://example.com/docs", headers = { Authorization = "Bearer secret" } })
    app:open("/work/shop")
    local session = app:current()
    naive.tools.describe(session)
    local answer = opened[1].spec.on_result
    answer { method = "POST", status = 200 }
    t.eq(true, naive.mcp.status(session.id).docs.ok)
    answer { method = "GET", status = 405, missed = 1 }
    t.eq({ docs = {} }, naive.mcp.status(session.id))
    answer { method = "POST", status = 401, missed = 3 }
    t.eq("credentials refused (401)", naive.mcp.status(session.id).docs.problem)
  end)

  t.it("does not show the answer of the earlier address beside a new one", function(app)
    local opened = relays()
    local function use(url)
      naive.mcp.add("docs", { url = url, headers = { Authorization = "Bearer secret" } })
    end
    local function shown()
      app:feed(":")
      app:filter("mcp")
      app:feed("<CR>")
      local dialog = app:dialog(140, 30)
      app:feed("<C-c>")
      return table.concat(dialog.rows, "\n") .. table.concat(dialog.preview, "\n")
    end
    app:open("/work/shop")
    use("https://example.com/v1")
    naive.tools.describe(app:current())
    opened[1].spec.on_result { method = "POST", status = 200 }
    local text = shown()
    assert(text:find("reachable · https://example.com/v1", 1, true), text)
    use("https://example.com/v2")
    text = shown()
    assert(text:find("not used yet · https://example.com/v2", 1, true) and not text:find("eachable"), text)
    use("https://example.com/v1")
    text = shown()
    assert(text:find("reachable · https://example.com/v1", 1, true), text)
  end)

  t.it("gives each session its own relay and closes the ones no longer used", function(app)
    local opened = relays()
    naive.mcp.add("docs", function(ctx)
      if ctx.project ~= "blog" then
        return { url = "https://example.com/mcp", headers = { Authorization = "Bearer " .. ctx.project } }
      end
    end)
    naive.mcp.add("tracker", { url = "https://example.com/tracker", headers = { ["X-Key"] = "k" } })
    local function servers(path)
      app:open(path)
      return select(3, naive.tools.describe(app:current()))
    end
    local shop, other = servers("/work/shop"), servers("/work/other")
    t.eq(4, #opened)
    assert(shop.docs.url ~= other.docs.url and shop.docs.headers.Authorization ~= other.docs.headers.Authorization)
    local blog = servers("/work/blog")
    t.eq(nil, blog.docs)
    t.eq(5, #opened)

    naive.mcp.remove("tracker")
    t.eq({ docs = other.docs }, servers("/work/other"))
    local closed = {}
    for _, relay in ipairs(opened) do
      closed[#closed + 1] = relay.closed and relay.spec.url or nil
    end
    t.eq({ "https://example.com/tracker" }, closed)

    app:open("/work/shop")
    local session = app:current().id
    t.eq({ docs = {}, tracker = {} }, naive.mcp.status(session))
    for _, relay in ipairs(opened) do
      if relay.url == shop.docs.url or relay.url == shop.tracker.url then
        relay.closed = true
        relay.spec.on_close()
      end
    end
    t.eq({}, naive.mcp.status(session))

    for _, relay in ipairs(opened) do
      if relay.url == other.docs.url then
        relay.closed = true
      end
    end
    local reopened = servers("/work/other")
    t.eq(6, #opened)
    assert(reopened.docs.url ~= other.docs.url, reopened.docs.url)
    t.eq("Bearer other", opened[6].spec.headers.Authorization)
  end)

  t.it("stops the turn instead of handing the headers to the provider", function(app)
    naive.mcp.add("docs", { url = "https://example.com/mcp", headers = { Authorization = "Bearer secret" } })
    app:open("/work/shop")
    local ok, message = pcall(naive.tools.describe, app:current())
    t.eq(false, ok)
    t.eq("MCP server docs · could not open its relay · Relays are not available here", message)
    naive.mcp.add(
      "docs",
      { url = "https://example.com/mcp", headers = { Authorization = "Bearer secret" }, relay = false }
    )
    local _, _, servers = naive.tools.describe(app:current())
    t.eq({ docs = { url = "https://example.com/mcp", headers = { Authorization = "Bearer secret" } } }, servers)
  end)

  t.it("shows in the inspector what each relayed server last answered", function(app)
    local opened = relays()
    for _, name in ipairs { "docs", "tracker", "search", "quiet", "later" } do
      naive.mcp.add(
        name,
        { url = "https://example.com/" .. name, headers = { Authorization = "Bearer secret-" .. name } }
      )
    end
    naive.mcp.add("direct", { url = "https://example.com/direct", headers = { ["X-Key"] = "secret" }, relay = false })
    app:open("/work/shop")
    local session = app:current().id
    t.eq({}, naive.mcp.status(session))
    naive.mcp.remove("later")
    naive.tools.describe(app:current())
    naive.mcp.add("later", { url = "https://example.com/later", headers = { Authorization = "Bearer secret-later" } })
    local answer = {}
    for _, relay in ipairs(opened) do
      answer[relay.spec.url:match("[^/]+$")] = relay.spec.on_result
    end
    answer.docs { method = "POST", status = 401 }
    answer.docs { method = "POST", status = 200 }
    answer.docs { method = "GET", status = 405 }
    answer.docs { method = "DELETE", status = 404 }
    answer.tracker { method = "POST", status = 200 }
    answer.tracker { method = "GET", status = 401 }
    answer.search {
      method = "POST",
      error = "error sending request · client error (Connect) · tcp connect error · Connection refused (os error 61)",
    }
    local status = naive.mcp.status(session)
    t.eq({ true, nil }, { status.docs.ok, status.docs.problem })
    t.eq(
      { false, "credentials refused (401)", "check its headers" },
      { status.tracker.ok, status.tracker.problem, status.tracker.hint }
    )
    t.eq({ "not reachable", "Connection refused (os error 61)" }, { status.search.problem, status.search.hint })
    t.eq({}, status.quiet)
    t.eq(nil, status.later)
    for result, problem in pairs {
      [{ method = "POST", status = 302 }] = { "redirected (302)", "check its url" },
      [{ method = "POST", status = 404 }] = { "not found (404)", "check its url" },
      [{ method = "POST", status = 400 }] = { "request refused (400)" },
      [{ method = "GET", status = 503 }] = { "server failed (503)" },
    } do
      t.eq({ false, problem[1], problem[2] }, { naive.mcp.judge(result) })
    end
    t.eq({ true }, { naive.mcp.judge { method = "GET", status = 304 } })

    app:feed(":")
    app:filter("mcp")
    app:feed("<CR>")
    local dialog = app:dialog(140, 30)
    local text = table.concat(dialog.rows, "\n")
    assert(text:find("✓ docs%s+reachable · https://example.com/docs"), text)
    assert(text:find("! tracker%s+credentials refused %(401%) · https://"), text)
    assert(text:find("! search%s+not reachable · https://example.com/search"), text)
    assert(text:find("quiet%s+no answer yet · https://example.com/quiet"), text)
    assert(text:find("later%s+not used yet · https://example.com/later"), text)
    assert(text:find("direct%s+https://example.com/direct%s*\n"), text)
    local preview = table.concat(dialog.preview, "\n")
    assert(preview:find("Headers · Authorization", 1, true), preview)
    assert(preview:find("Through Naive", 1, true) and preview:find("Reachable · answered just now", 1, true), preview)
    app:feed("<Down>")
    preview = preview .. table.concat(app:dialog(140, 30).preview, "\n")
    assert(preview:find("Credentials refused (401) · check its headers · just now", 1, true), preview)
    app:feed("<Down>")
    preview = preview .. table.concat(app:dialog(140, 30).preview, "\n")
    assert(preview:find("Not reachable · Connection refused (os error 61) · just now", 1, true), preview)
    local all = text .. preview
    assert(
      not all:find("secret", 1, true) and not all:find("token", 1, true) and not all:find("127.0.0.1", 1, true),
      all
    )
  end)

  ---Run a case with a synthetic sign-in server and remove its files afterwards.
  ---@param name string
  ---@param body fun(world: OAuthWorld, app: TestApp, opened: table[])
  local function signing(name, body)
    t.it(name, function(app)
      local world = stub.new(app)
      local ok, problem = pcall(body, world, app, relays())
      world.cleanup()
      if not ok then
        error(problem, 0)
      end
    end)
  end

  ---@param app TestApp
  ---@return string text The rows and the preview of the inspector, which stays open.
  local function inspector(app)
    app:feed(":")
    app:filter("mcp")
    app:feed("<CR>")
    local dialog = app:dialog()
    return table.concat(dialog.rows, "\n") .. "\n" .. table.concat(dialog.preview, "\n")
  end

  ---@param relay table
  ---@param status? integer
  ---@param asked? string
  local function answer(world, relay, status, asked, generation)
    world.act(function()
      relay.spec.on_result {
        generation = generation or relay.generation,
        method = "POST",
        status = status,
        headers = { ["www-authenticate"] = asked },
      }
    end)
  end

  signing("uses one registry snapshot for renewal and provider startup", function(world, app)
    local ctx = context(app, "/work/shop")
    local session, reads = app:current(), 0
    naive.mcp.add("docs", function()
      reads = reads + 1
      naive.mcp.remove("docs")
      return { url = world.server, oauth = true }
    end)
    world.act(function()
      naive.dispatch("session.before_submit", { session = session })
    end)
    local _, _, servers = naive.tools.describe(session)
    assert(servers and servers.docs and not servers.docs.oauth)
    t.eq(1, reads)
    t.eq(nil, naive.mcp.prepare(ctx))
  end)

  signing("uses a wider audience only by explicit choice", function(world, app)
    local parent = "https://mcp.example.com"
    world.protected.resource = parent
    local ctx = context(app, "/work/shop")
    for _, other in ipairs { "https://other.example.com", parent .. "/mc", parent .. "/mcp/sub", parent .. "?x" } do
      assert(not pcall(naive.mcp.add, "docs", { url = world.server, oauth = { resource = other } }))
    end
    naive.mcp.add("docs", { url = world.server, oauth = { resource = parent } })
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    t.eq(parent, world.asked().resource)
    world.approve()
    naive.mcp.prepare(ctx)
    world.advance(3300)
    t.eq(parent, world.grants[1].resource)
    t.eq(parent, world.grants[2].resource)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    t.eq(nil, naive.mcp.account("docs", ctx):token())
  end)

  signing("explains invalid_target without accepting broader access", function(world, app)
    world.protected.resource = "https://mcp.example.com"
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local ctx = context(app, "/work/shop")
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    world.refuse = "invalid_target"
    world.approve()
    local text = inspector(app)
    assert(text:find("invalid_target", 1, true) and text:find('resource = "https://mcp.example.com"', 1, true), text)
  end)

  for _, failure in ipairs { "first", "restart", "outage" } do
    signing("tracks provider connection state after " .. failure, function(world, app, opened)
      naive.mcp.add("docs", { url = world.server, oauth = true })
      local ctx = context(app, "/work/shop")
      world.act(function()
        naive.mcp.sign_in("docs", ctx)
      end)
      world.approve()
      local before = naive.mcp.prepare(ctx).docs.revision
      if failure == "first" then
        answer(world, opened[1], 503)
        t.eq(before, naive.mcp.prepare(ctx).docs.revision)
        world.advance(30)
      else
        answer(world, opened[1], 200)
        if failure == "restart" then
          local session = app:current()
          world.act(function()
            naive.dispatch("session.signal", { session = session, data = { kind = "mcp_connect", name = "docs" } })
          end)
          answer(world, opened[1], 401)
        else
          world.down = true
          world.advance(3601)
          world.down = nil
          world.advance(60)
        end
      end
      local after = naive.mcp.prepare(ctx).docs.revision
      t.eq(failure == "outage", before == after)
    end)
  end

  signing("retries a hung initialization after an overlapping turn", function(world, app, opened)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local ctx = context(app, "/work/shop")
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    world.approve()
    local function revision()
      return naive.mcp.prepare(ctx).docs.revision
    end
    local first = revision()
    local relay = opened[1]
    local sent = relay.generation
    t.eq(first, revision())
    world.act(function()
      relay.spec.on_result {
        method = "POST",
        generation = sent,
        cancelled = true,
        error = "The caller disconnected",
      }
    end)
    world.advance(29)
    t.eq(first, revision())
    world.advance(1)
    local retry = revision()
    assert(retry ~= first)
    t.eq(sent, relay.generation)
    world.act(function()
      relay.spec.on_result { method = "GET", generation = sent, cancelled = true, error = "The caller disconnected" }
    end)
    world.advance(60)
    t.eq(retry, revision())
    answer(world, relay, 200)
    local healthy = naive.mcp.status(ctx.session)
    t.eq(true, healthy.docs.ok)
    for _, method in ipairs { "POST", "GET" } do
      world.act(function()
        relay.spec.on_result { method = method, generation = sent, cancelled = true, error = "The caller disconnected" }
      end)
      t.eq(healthy, naive.mcp.status(ctx.session))
    end
    world.advance(900)
    t.eq(retry, revision())
  end)

  signing("keeps late server failures across header changes", function(world, app, opened)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local ctx = context(app, "/work/shop")
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    world.approve()
    local first = naive.mcp.prepare(ctx).docs.revision
    local relay = opened[1]
    local sent = relay.generation
    naive.mcp.add("docs", { url = world.server, oauth = true, headers = { Team = "new" } })
    t.eq(first, naive.mcp.prepare(ctx).docs.revision)
    assert(sent ~= relay.generation)
    answer(world, relay, 503, nil, sent)
    t.eq("server failed (503)", naive.mcp.status(ctx.session).docs.problem)
    answer(world, relay, 403, 'Bearer error="insufficient_scope"', sent)
    t.eq("server failed (503)", naive.mcp.status(ctx.session).docs.problem)
    world.advance(30)
    assert(first ~= naive.mcp.prepare(ctx).docs.revision)
  end)

  signing("retries an abandoned initialization and clears its deadline on renewal", function(world, app, opened)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local ctx = context(app, "/work/shop")
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    world.approve()
    local function revision()
      return naive.mcp.prepare(ctx).docs.revision
    end
    local function abandon()
      world.act(function()
        opened[1].spec.on_result { method = "POST", cancelled = true, error = "The caller disconnected" }
      end)
    end
    local first = revision()
    abandon()
    world.advance(29)
    t.eq(first, revision())
    world.advance(1)
    local retry = revision()
    assert(retry ~= first)
    abandon()
    answer(world, opened[1], 401)
    local renewed = revision()
    assert(renewed ~= retry)
    world.advance(60)
    t.eq(renewed, revision())
    abandon()
    answer(world, opened[1], 200)
    world.advance(120)
    t.eq(renewed, revision())
  end)

  signing("backs off failed connections until success or sign-in", function(world, app, opened)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local ctx = context(app, "/work/shop")
    local function sign_in()
      world.act(function()
        naive.mcp.sign_in("docs", ctx)
      end)
      world.approve()
    end
    local function revision()
      return naive.mcp.prepare(ctx).docs.revision
    end
    sign_in()
    local before = revision()
    local function retry(status, delay)
      answer(world, opened[1], status)
      world.advance(delay - 1)
      t.eq(before, revision())
      answer(world, opened[1], status)
      world.advance(1)
      local after = revision()
      assert(after ~= before)
      t.eq(after, revision())
      before = after
    end
    for _, delay in ipairs { 30, 60, 120, 240, 480, 600, 600 } do
      retry(503, delay)
    end
    answer(world, opened[1], 200)
    local session = app:current()
    world.act(function()
      naive.dispatch("session.signal", { session = session, data = { kind = "mcp_connect", name = "docs" } })
    end)
    world.advance(60)
    t.eq(before, revision())
    retry(404, 30)
    retry(500, 60)
    answer(world, opened[1], 500)
    sign_in()
    assert(before ~= revision())
    before = revision()
    retry(nil, 30)
  end)

  signing("renews an expired grant before the first turn", function(world, app, opened)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local ctx = context(app, "/work/shop")
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    world.approve()
    world.clock = world.clock + world.life
    local session = app:current()
    world.act(function()
      naive.dispatch("session.before_submit", { session = session })
    end)
    naive.mcp.prepare(ctx)
    t.eq("Bearer access-2", opened[1].spec.headers.Authorization)
  end)

  signing("respects the retry delay across turns while offline", function(world, app, opened)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local ctx = context(app, "/work/shop")
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    world.approve()
    world.clock = world.clock + world.life
    local session = app:current()
    world.down = true
    for _ = 1, 2 do
      world.act(function()
        naive.dispatch("session.before_submit", { session = session })
      end)
      naive.mcp.prepare(ctx)
    end
    t.eq(2, #world.grants)
    t.eq(nil, opened[1].spec.headers.Authorization)
    world.down = nil
    world.advance(59)
    t.eq(2, #world.grants)
    world.advance(1)
    t.eq("Bearer access-2", opened[1].spec.headers.Authorization)
  end)

  signing("limits the wait for renewal and reconnects when it finishes", function(world, app, opened)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local ctx = context(app, "/work/shop")
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    world.approve()
    world.clock = world.clock + world.life
    local session = app:current()
    local resume, before
    local grant = world.routes[world.meta.token_endpoint]
    world.routes[world.meta.token_endpoint] = function(request)
      naive.task.wait(function(done)
        resume = done
      end)
      return grant(request)
    end
    world.act(function()
      naive.task.spawn(function()
        naive.dispatch("session.before_submit", { session = session })
        before = naive.mcp.prepare(ctx).docs
      end)
    end)
    assert(resume and not before)
    world.advance(5)
    assert(before and not opened[1].spec.headers.Authorization)
    world.act(resume)
    t.eq("Bearer access-2", opened[1].spec.headers.Authorization)
    assert(naive.mcp.prepare(ctx).docs.revision ~= before.revision)
  end)

  signing("refreshes each conversation once on sign-in but not on routine renewal", function(world, app)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local a, b = context(app, "/work/a"), context(app, "/work/b")
    local first, second = naive.mcp.prepare(a).docs, naive.mcp.prepare(b).docs
    world.act(function()
      naive.mcp.sign_in("docs", a)
    end)
    world.approve()
    local current = naive.mcp.prepare(a).docs
    assert(current.revision ~= first.revision)
    t.eq({ first.url, first.headers }, { current.url, current.headers })
    world.advance(3300)
    t.eq(current, naive.mcp.prepare(a).docs)
    assert(second.revision ~= naive.mcp.prepare(b).docs.revision)
  end)

  signing("keeps an initialized conversation running through a successful 401 renewal", function(world, app, opened)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local ctx = context(app, "/work/shop")
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    world.approve()
    local before = naive.mcp.prepare(ctx)
    answer(world, opened[1], 200)
    answer(world, opened[1], 401)
    t.eq("Bearer access-2", opened[1].spec.headers.Authorization)
    t.eq(before, naive.mcp.prepare(ctx))
  end)

  signing("ignores late refusals for a previous relay generation", function(world, app, opened)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local ctx = context(app, "/work/shop")
    naive.mcp.prepare(ctx)
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    world.approve()
    local relay = opened[1]
    local old = relay.generation
    answer(world, relay, 401)
    for _ = 1, 3 do
      answer(world, relay, 401, nil, old)
    end
    t.eq(2, #world.grants)
    t.eq("Bearer access-2", relay.spec.headers.Authorization)
  end)

  t.it("lets plugins revise a server without changing its address", function(app)
    naive.mcp.add("docs", { url = "https://docs.example.com", revision = "two" })
    t.eq("two", naive.mcp.prepare(context(app, "/work/shop")).docs.revision)
  end)

  signing("relays a server that signs in and never stops the turn for it", function(world, app, opened)
    naive.mcp.add("docs", { url = "https://mcp.example.com/mcp", oauth = true, headers = { ["X-Team"] = "docs" } })
    local ctx = context(app, "/work/shop")
    t.eq({ name = "docs", resource = "https://mcp.example.com/mcp" }, naive.mcp.resolve(ctx).docs.oauth)
    local _, _, servers = naive.tools.describe(app:current())
    local relay = opened[1]
    t.eq({ relay.url, { Authorization = "Bearer " .. relay.token } }, { servers.docs.url, servers.docs.headers })
    t.eq({ ["X-Team"] = "docs" }, relay.spec.headers)
    t.eq({ "www-authenticate" }, relay.spec.report)
    t.eq(
      "The MCP server docs needs a sign-in. Ask the user to type :mcp in Naive, select docs and press Ctrl-s. "
        .. "The tools return on the next turn after sign-in.",
      relay.spec.replace[401]
    )
    local challenge = 'Bearer resource_metadata="https://mcp.example.com/meta", scope="files:read"'
    answer(world, relay, 401, challenge)
    t.eq("sign in needed", naive.mcp.status(ctx.session).docs.problem)
    t.eq(0, #world.requests)

    world.routes["https://mcp.example.com/meta"] =
      world.routes["https://mcp.example.com/.well-known/oauth-protected-resource/mcp"]
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    t.eq("https://mcp.example.com/meta", world.requests[1].url)
    t.eq("files:read", world.asked().scope)
    t.eq("Sign in to docs in the browser · :mcp has the address", app:notice())
    t.eq({ ["X-Team"] = "docs" }, relay.spec.headers)
    world.approve()
    t.eq("Signed in to docs", app:notice())
    t.eq({ ["X-Team"] = "docs", Authorization = "Bearer access-1" }, relay.spec.headers)
    assert(relay.spec.replace[401]:find("renewing its sign-in to the MCP server docs", 1, true))
    local _, _, again = naive.tools.describe(app:current())
    assert(again.docs.revision ~= servers.docs.revision)
    t.eq({ servers.docs.url, servers.docs.headers, 1 }, { again.docs.url, again.docs.headers, #opened })
    answer(world, relay, 200)
    t.eq(true, naive.mcp.status(ctx.session).docs.ok)
    answer(world, relay, 403, 'Bearer error="insufficient_scope", scope="files:write"')
    t.eq(
      { "more access needed", "sign in again to grant it" },
      { naive.mcp.status(ctx.session).docs.problem, naive.mcp.status(ctx.session).docs.hint }
    )
    t.eq("Bearer access-1", relay.spec.headers.Authorization)
    world.advance(3300)
    answer(world, relay, 403, 'Bearer error="access_denied"')
    t.eq("more access needed", naive.mcp.status(ctx.session).docs.problem)
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    t.eq("files:write files:read", world.asked().scope)
  end)

  signing("keeps concurrent server callbacks and sign-outs separate", function(world, app, opened)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local issues_url = "https://issues.example.com/mcp"
    world.routes["https://issues.example.com/.well-known/oauth-protected-resource/mcp"] = function()
      return {
        status = 200,
        body = naive.json.encode { resource = issues_url, authorization_servers = { world.issuer } },
      }
    end
    naive.mcp.add("issues", { url = issues_url, oauth = true })
    local ctx = context(app, "/work/shop")
    naive.mcp.prepare(ctx)
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    local first, listener = world.opened, world.listener
    world.act(function()
      naive.mcp.sign_in("issues", ctx)
    end)
    assert(listener ~= world.listener and first ~= world.opened)
    world.approve()
    world.opened, world.listener = first, listener
    world.approve()
    local docs, issues = naive.mcp.account("docs", ctx), naive.mcp.account("issues", ctx)
    t.eq({ "access-2", "access-1" }, { docs:token(), issues:token() })
    world.act(function()
      naive.mcp.sign_out("issues", ctx)
    end)
    t.eq({ "access-2", nil, 2 }, { docs:token(), issues:token(), #opened })
    assert(not world.saved():find("access-1", 1, true))
  end)

  signing("stops renewal when a server is removed and resumes on reuse", function(world, app, opened)
    local spec = { url = world.server, oauth = true }
    naive.mcp.add("docs", spec)
    local ctx = context(app, "/work/shop")
    naive.mcp.prepare(ctx)
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    world.approve()
    naive.mcp.remove("docs")
    t.eq(true, opened[1].closed)
    t.eq(nil, world.next_timer())
    world.advance(3301)
    t.eq(1, #world.to(world.meta.token_endpoint))

    naive.mcp.add("docs", spec)
    naive.mcp.prepare(ctx)
    world.advance(1)
    t.eq("Bearer access-2", opened[2].spec.headers.Authorization)
    naive.mcp.clear()
    t.eq(nil, world.next_timer())
    world.advance(3301)
    t.eq(2, #world.to(world.meta.token_endpoint))
  end)

  signing("renews only while a session still uses the account", function(world, app, opened)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local shop = context(app, "/work/shop")
    naive.mcp.prepare(shop)
    world.act(function()
      naive.mcp.sign_in("docs", shop)
    end)
    world.approve()
    naive.mcp.prepare(context(app, "/work/blog"))
    opened[1].closed = true
    opened[1].spec.on_close()
    world.advance(3301)
    t.eq("Bearer access-2", opened[2].spec.headers.Authorization)
    opened[2].closed = true
    opened[2].spec.on_close()
    world.advance(3301)
    t.eq(2, #world.to(world.meta.token_endpoint))
  end)

  signing("inspecting or signing in before the first turn leaves no renewal watcher", function(world, app, opened)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local ctx = context(app, "/work/shop")
    inspector(app)
    app:feed("<C-s>")
    world.approve()
    t.eq("Signed in to docs", app:notice())
    assert(inspector(app):find("signed in", 1, true))
    app:close()
    t.eq("signed_in", naive.mcp.account("docs", ctx):status().state)
    t.eq(0, #opened)
    world.advance(3301)
    t.eq(1, #world.to(world.meta.token_endpoint))
  end)

  signing("Ctrl-x cancels a second sign-in without signing out", function(world, app, opened)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local ctx = context(app, "/work/shop")
    naive.mcp.prepare(ctx)
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    world.approve()
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    inspector(app)
    app:feed("<C-x>")
    t.eq("Bearer access-1", opened[1].spec.headers.Authorization)
    t.eq("signed_in", naive.mcp.account("docs", ctx):status().state)
    assert(world.listener.closed)
  end)

  signing("a 401 during consent asks the caller to wait for sign-in", function(world, app, opened)
    naive.mcp.add("docs", { url = world.server, oauth = true })
    local ctx = context(app, "/work/shop")
    naive.mcp.prepare(ctx)
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    world.approve()
    world.act(function()
      naive.mcp.sign_in("docs", ctx)
    end)
    answer(world, opened[1], 401)
    t.eq("signing in", naive.mcp.status(ctx.session).docs.problem)
    assert(not opened[1].spec.replace[401]:find("renewing"))
    t.eq(1, #world.grants)
  end)

  signing("shares one sign-in between sessions and renews it when the server refuses it", function(world, app, opened)
    naive.mcp.add("docs", { url = "https://mcp.example.com/mcp", oauth = true })
    local shop = context(app, "/work/shop")
    naive.tools.describe(app:current())
    world.act(function()
      naive.mcp.sign_in("docs", shop)
    end)
    world.approve()
    local blog = context(app, "/work/blog")
    naive.tools.describe(app:current())
    t.eq(2, #opened)
    local first, second = opened[1], opened[2]
    t.eq(
      { "Bearer access-1", "Bearer access-1" },
      { first.spec.headers.Authorization, second.spec.headers.Authorization }
    )

    answer(world, first, 401, 'Bearer error="invalid_token"')
    t.eq({
      grant_type = "refresh_token",
      refresh_token = "refresh-1",
      client_id = "client-1",
      resource = "https://mcp.example.com/mcp",
    }, world.grants[2])
    t.eq(
      { "Bearer access-2", "Bearer access-2" },
      { first.spec.headers.Authorization, second.spec.headers.Authorization }
    )
    t.eq(nil, naive.mcp.status(shop.session).docs.problem)
    t.eq(nil, naive.mcp.status(blog.session).docs.ok)
    world.advance(3300)
    t.eq(
      { "Bearer access-3", "Bearer access-3" },
      { first.spec.headers.Authorization, second.spec.headers.Authorization }
    )

    answer(world, first, 200)
    for _ = 1, 2 do
      world.advance(60)
      answer(world, second, 401)
    end
    t.eq("Bearer access-5", first.spec.headers.Authorization)
    world.advance(60)
    answer(world, second, 401)
    t.eq({ nil, nil }, { first.spec.headers.Authorization, second.spec.headers.Authorization })
    assert(second.spec.replace[401]:find("needs a sign-in", 1, true))
    local account = naive.mcp.account("docs", blog)
    t.eq({ state = "signed_out", problem = "the server refused the tokens of its own sign-in" }, account:status())

    world.act(function()
      naive.mcp.sign_in("docs", blog)
    end)
    world.approve()
    answer(world, first, 200)
    world.refuse = "invalid_grant"
    world.advance(60)
    answer(world, first, 401)
    t.eq({ nil, "the sign-in ended · sign in again" }, { second.spec.headers.Authorization, account:status().problem })
    world.refuse = nil
    world.act(function()
      naive.mcp.sign_in("docs", blog)
    end)
    world.approve()
    first.closed = true
    first.spec.on_close()
    t.eq({}, naive.mcp.status(shop.session))
    t.eq({ "Bearer access-7", "access-7" }, { second.spec.headers.Authorization, account:token() })
  end)

  signing("signs in and out from the inspector without showing a token", function(world, app, opened)
    naive.mcp.add("docs", { url = "https://mcp.example.com/mcp", oauth = { client_id = "my-app", port = 8976 } })
    naive.mcp.add("plain", { url = "https://example.com/plain", headers = { ["X-Key"] = "mine" } })
    app:open("/work/shop")
    local seen = {}
    local function look()
      local text = inspector(app)
      seen[#seen + 1] = text
      return text
    end
    local text = look()
    assert(text:find("docs%s+sign in needed · https://mcp%.example"), text)
    assert(text:find("Sign in needed · press Ctrl-s to sign in with the browser", 1, true), text)
    assert(text:find("the agent gets a local address and Naive adds the sign-in", 1, true), text)

    app:feed("<C-s>")
    t.eq(nil, app:dialog())
    t.eq("Sign in to docs in the browser · :mcp has the address", app:notice())
    text = look()
    assert(text:find("docs%s+signing in · https://mcp%.example"), text)
    assert(text:find("Signing in · finish in the browser, or press Ctrl-x to stop", 1, true), text)
    assert(text:find("https://auth.example.com/authorize?", 1, true), text)
    app:feed("<C-y>")
    t.eq("Copied the sign-in address of docs", app:notice())

    world.approve()
    t.eq("Signed in to docs", app:notice())
    text = look()
    assert(text:find("docs%s+signed in · https://mcp%.example"), text)
    assert(text:find("Signed in · expires in 1 h", 1, true), text)
    app:close()
    naive.tools.describe(app:current())
    local docs = opened[1].spec.url == "https://mcp.example.com/mcp" and opened[1] or opened[2]
    answer(world, docs, 200)
    text = look()
    assert(text:find("Reachable · answered just now", 1, true), text)
    app:close()
    world.advance(60)
    world.down = true
    answer(world, docs, 401)
    text = look()
    assert(text:find("retrying", 1, true), text)
    t.eq(nil, docs.spec.headers.Authorization)
    assert(world.saved():find("refresh-1", 1, true))
    app:close()
    world.down = nil
    world.advance(60)
    t.eq("Bearer access-2", docs.spec.headers.Authorization)

    look()
    app:feed("<Down>")
    app:feed("<C-s>")
    t.eq("plain has no sign-in · add oauth = true to it", app:notice())
    look()
    app:feed("<C-x>")
    t.eq("Signed out of docs", app:notice())
    text = look()
    assert(text:find("docs%s+sign in needed"), text)
    t.eq(nil, docs.spec.headers.Authorization)

    app:feed("<C-s>")
    world.approve("error=access_denied")
    t.eq("Could not sign in to docs · the sign-in was declined", app:notice())
    text = look()
    assert(text:find("docs%s+sign%-in failed"), text)
    assert(text:find("Sign-in failed · the sign-in was declined · press Ctrl-s to try again", 1, true), text)
    for _, shown in ipairs(seen) do
      for _, secret in ipairs { "access%-%d", "refresh%-%d", "code%-%d", "mine" } do
        assert(not shown:find(secret), shown)
      end
    end
  end)
end)
