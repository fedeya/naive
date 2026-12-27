local t = require("test")

local function context(app, path)
  app:open(path)
  return naive.tools.context(app:current())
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
    assert(text:find("docs%s+https://example.com/mcp"), text)
    assert(text:find("Environment · DATABASE_URL", 1, true), text)
    assert(not text:find("secret", 1, true) and not text:find("elsewhere", 1, true), text)
  end)
end)
