local t = require("test")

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
    if refused and refused[spec.url] then return nil, refused[spec.url] end
    local id = #opened + 1
    local relay = { url = "http://127.0.0.1:4000/" .. id, token = "token" .. id, spec = spec, changes = 0 }
    function relay.set(self, changed)
      if self.closed then return false, "The relay is closed" end
      self.spec, self.changes = changed, self.changes + 1
      return true
    end
    function relay.close(self) self.closed = true end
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
    t.eq({ browser = { command = "npx", args = { "@playwright/mcp@latest" } } },
      naive.mcp.resolve(context(app, "/work/blog")))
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
    -- A missing entry would reach the provider as a null.
    for _, args in ipairs({ { "a", nil, "c", "d" }, { [2] = "b" }, { nil, "b" }, { "a", [1.5] = "b" } }) do
      t.eq("MCP server docs · args must be a list of text", problem("docs", { command = "x", args = args }))
    end
    t.eq("MCP server docs · env must map names to text", problem("docs", { command = "x", env = { PORT = 80 } }))
    t.eq("MCP server docs · relay must be true or false", problem("docs", { url = "https://x.dev", relay = "yes" }))
    t.eq("MCP server docs · relay needs a url", problem("docs", { command = "x", relay = false }))
    assert(problem("naive", { command = "x" }):find("built-in server", 1, true))
    -- Claude Code separates the server and the tool with two underscores.
    for _, name in ipairs({ "naive__docs", "my__docs", "docs___x" }) do
      assert(problem(name, { command = "x" }):find("without __", 1, true))
    end
    -- OpenCode uses one.
    assert(problem("naive_docs", { command = "x" }):find("prefix of the built-in server", 1, true))
    -- One at either end would join the two that separate a tool.
    for _, name in ipairs({ "app_", "_app", "_" }) do
      t.eq("expected a server name that does not start or end with _", (problem(name, { command = "x" }):gsub("^.-:%d+: ", "")))
    end
    assert(problem("my.docs", { command = "x" }):find("letters, digits", 1, true))
    naive.mcp.add("late", function() return { command = "x", args = "y" } end)
    local ok, message = pcall(naive.mcp.resolve, context(app, "/one"))
    t.eq(false, ok)
    t.eq("MCP server late · args must be a list of text", message)
  end)

  t.it("shows servers in the inspector without their private values", function(app)
    naive.mcp.add("database", { command = "db-mcp", args = { "--read-only" }, env = { DATABASE_URL = "postgres://secret" } })
    naive.mcp.add("docs", { url = "https://example.com/mcp", headers = { Authorization = "Bearer secret" } })
    naive.mcp.add("elsewhere", function(ctx)
      if ctx.project == "other" then return { command = "x" } end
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
    -- Looking at the servers opens nothing and shows them as written.
    local written = naive.mcp.resolve(ctx)
    t.eq({ url = "https://example.com/mcp", headers = { Authorization = "Bearer secret" }, relay = true }, written.docs)
    t.eq({ url = "https://example.com/direct", headers = { ["X-Key"] = "mine" } }, written.direct)
    t.eq({}, opened)

    local _, _, servers = naive.tools.describe(app:current())
    t.eq(2, #opened)
    local by_url = {}
    for _, relay in ipairs(opened) do by_url[relay.spec.url] = relay end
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
    -- One address for each server. Naive forwards no path or query of the agent.
    t.eq(nil, docs.spec.paths)
    t.eq({ "accept", "content-type", "last-event-id", "mcp-*" }, docs.spec.forward)
    t.eq({ "mcp-session-id" }, docs.spec.claim)
    t.eq(8 * 1024 * 1024, docs.spec.max_bytes)

    -- A long-lived provider keeps its entry, so the next turn changes the relay in place.
    naive.mcp.add("docs", { url = "https://example.com/mcp", headers = { Authorization = "Bearer rotated" } })
    local _, _, again = naive.tools.describe(app:current())
    t.eq(servers.docs, again.docs)
    t.eq(2, #opened)
    t.eq({ 1, "Bearer rotated" }, { docs.changes, docs.spec.headers.Authorization })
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
    opened[1].spec.on_result({ method = "POST", status = 200 })
    t.eq(true, naive.mcp.status(session).docs.ok)

    -- What the first server issued and what is known about it say nothing about the second.
    local second = use("https://example.com/v2")
    t.eq({ 2, true, nil }, { #opened, opened[1].closed, opened[2].closed })
    assert(first.url ~= second.url and first.headers.Authorization ~= second.headers.Authorization)
    t.eq({ docs = {} }, naive.mcp.status(session))
    opened[1].spec.on_result({ method = "POST", status = 200 })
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
        if not relay.closed then urls[#urls + 1] = relay.spec.url:match("[^/]+$") end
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

    -- One relay cannot open. The new ones around it do not stay behind.
    naive.mcp.remove("removed")
    add("moved", "https://example.com/elsewhere")
    add("before")
    add("broken")
    add("after")
    refused["https://example.com/broken"] = "no more ports"
    fails("MCP server broken · could not open its relay · no more ports")
    t.eq({ "kept" }, live())
    t.eq({ kept = {} }, naive.mcp.status(session))

    -- The same goes for an error while it opens and for one in a function.
    add("removed")
    refused["https://example.com/broken"] = nil
    naive.tools.describe(app:current())
    t.eq({ "after", "before", "broken", "elsewhere", "kept", "removed" }, live())
    naive.mcp.remove("removed")
    naive.mcp.add("before", function() error("no token yet", 0) end)
    fails("no token yet")
    t.eq({ "after", "before", "broken", "elsewhere", "kept" }, live())
    naive.mcp.remove("after")
    add("before")
    add("another")
    local open = naive.net.relay
    naive.net.relay = function() error("out of memory", 0) end
    fails("out of memory")
    t.eq({ "before", "broken", "elsewhere", "kept" }, live())

    -- Once it works again, the ones that stayed keep their address.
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
    -- Each change happens inside a function that Naive calls for a server.
    local changes = {
      ["removes itself"] = function() naive.mcp.remove("once") end,
      ["removes an earlier one"] = function() naive.mcp.remove("first") end,
      ["removes a later one"] = function() naive.mcp.remove("last") end,
      ["removes all of them"] = function() naive.mcp.clear() end,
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
      -- The turn gets the servers of the moment when it started.
      local got = {}
      for key, spec in pairs(servers) do
        got[#got + 1] = key
        assert(spec.url:find("^http://127%.0%.0%.1") and not spec.headers.Authorization:find("secret", 1, true),
          name .. " · " .. key .. " · " .. spec.url)
      end
      table.sort(got)
      t.eq({ "first", "last", "once" }, got)
      local urls = {}
      for i = before + 1, #opened do urls[#urls + 1] = opened[i].spec.url:match("[^/]+$") end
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
    naive.instructions.add("broken", function() error("no rules today", 0) end)
    local ok, message = pcall(naive.tools.describe, session)
    t.eq({ false, "no rules today" }, { ok, message })
    -- Nothing opens for a turn that does not start.
    t.eq({ 2, nil, true }, { #opened, opened[1].closed, opened[2].closed })
    t.eq({ kept = {} }, naive.mcp.status(session.id))

    -- The same goes for a server that the failing part removes and for a wrong server.
    naive.mcp.remove("new")
    naive.mcp.add("wrong", function() error("no token yet", 0) end)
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
    opened[1].set = function() return false, "Invalid header Authorization" end
    refused["https://example.com/docs"] = "Invalid header Authorization"
    local ok, message = use("Bearer\nwrong")
    t.eq({ false, "MCP server docs · could not open its relay · Invalid header Authorization" }, { ok, message })
    -- The agent goes on with the address that it has.
    t.eq({ 1, nil }, { #opened, opened[1].closed })
    opened[1].set, refused["https://example.com/docs"] = set, nil
    local _, _, _, servers = use("Bearer second")
    t.eq({ 1, opened[1].url }, { #opened, servers.docs.url })
  end)

  t.it("forgets the last answer when it missed some", function(app)
    local opened = relays()
    naive.mcp.add("docs", { url = "https://example.com/docs", headers = { Authorization = "Bearer secret" } })
    app:open("/work/shop")
    local session = app:current()
    naive.tools.describe(session)
    local answer = opened[1].spec.on_result
    answer({ method = "POST", status = 200 })
    t.eq(true, naive.mcp.status(session.id).docs.ok)
    -- A 405 for the event stream says nothing, and the lost one may have been a refusal.
    answer({ method = "GET", status = 405, missed = 1 })
    t.eq({ docs = {} }, naive.mcp.status(session.id))
    answer({ method = "POST", status = 401, missed = 3 })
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
    opened[1].spec.on_result({ method = "POST", status = 200 })
    local text = shown()
    assert(text:find("reachable · https://example.com/v1", 1, true), text)
    use("https://example.com/v2")
    text = shown()
    assert(text:find("not used yet · https://example.com/v2", 1, true) and not text:find("eachable"), text)
    -- The relay is still the one of the last turn.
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

    -- Removing a server ends its relay with the next turn of each session.
    naive.mcp.remove("tracker")
    t.eq({ docs = other.docs }, servers("/work/other"))
    local closed = {}
    for _, relay in ipairs(opened) do closed[#closed + 1] = relay.closed and relay.spec.url or nil end
    t.eq({ "https://example.com/tracker" }, closed)

    -- The host ends the relays of a deleted session and says so.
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

    -- If the host no longer has a relay, the next turn opens another.
    for _, relay in ipairs(opened) do
      if relay.url == other.docs.url then relay.closed = true end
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
    -- Opting out is a decision of the user.
    naive.mcp.add("docs", { url = "https://example.com/mcp", headers = { Authorization = "Bearer secret" }, relay = false })
    local _, _, servers = naive.tools.describe(app:current())
    t.eq({ docs = { url = "https://example.com/mcp", headers = { Authorization = "Bearer secret" } } }, servers)
  end)

  t.it("shows in the inspector what each relayed server last answered", function(app)
    local opened = relays()
    for _, name in ipairs({ "docs", "tracker", "search", "quiet", "later" }) do
      naive.mcp.add(name, { url = "https://example.com/" .. name, headers = { Authorization = "Bearer secret-" .. name } })
    end
    naive.mcp.add("direct", { url = "https://example.com/direct", headers = { ["X-Key"] = "secret" }, relay = false })
    app:open("/work/shop")
    local session = app:current().id
    t.eq({}, naive.mcp.status(session))
    naive.mcp.remove("later")
    naive.tools.describe(app:current())
    naive.mcp.add("later", { url = "https://example.com/later", headers = { Authorization = "Bearer secret-later" } })
    local answer = {}
    for _, relay in ipairs(opened) do answer[relay.spec.url:match("[^/]+$")] = relay.spec.on_result end
    answer.docs({ method = "POST", status = 401 })
    answer.docs({ method = "POST", status = 200 })
    -- A server may refuse to open an event stream. That says nothing about it.
    answer.docs({ method = "GET", status = 405 })
    answer.docs({ method = "DELETE", status = 404 })
    answer.tracker({ method = "POST", status = 200 })
    answer.tracker({ method = "GET", status = 401 })
    answer.search({
      method = "POST",
      error = "error sending request · client error (Connect) · tcp connect error · Connection refused (os error 61)",
    })
    local status = naive.mcp.status(session)
    t.eq({ true, nil }, { status.docs.ok, status.docs.problem })
    t.eq({ false, "credentials refused (401)", "check its headers" },
      { status.tracker.ok, status.tracker.problem, status.tracker.hint })
    t.eq({ "not reachable", "Connection refused (os error 61)" }, { status.search.problem, status.search.hint })
    t.eq({}, status.quiet)
    t.eq(nil, status.later)
    for result, problem in pairs({
      [{ method = "POST", status = 302 }] = { "redirected (302)", "check its url" },
      [{ method = "POST", status = 404 }] = { "not found (404)", "check its url" },
      [{ method = "POST", status = 400 }] = { "request refused (400)" },
      [{ method = "GET", status = 503 }] = { "server failed (503)" },
    }) do
      t.eq({ false, problem[1], problem[2] }, { naive.mcp.judge(result) })
    end
    -- "Not modified" sends nobody elsewhere.
    t.eq({ true }, { naive.mcp.judge({ method = "GET", status = 304 }) })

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
    assert(not all:find("secret", 1, true) and not all:find("token", 1, true) and not all:find("127.0.0.1", 1, true), all)
  end)
end)
