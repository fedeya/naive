local t = require("test")
local import = require("naive.import")

local function source(name, items, reason)
  return { name = name, list = function(done) done(items, reason) end }
end

local function item(id, fields)
  local value = { backend = "codex", id = id, cwd = "/work/" .. id, title = "Chat " .. id, updated = 100 }
  for key, field in pairs(fields or {}) do value[key] = field end
  return value
end

local function notices()
  local messages, notify = {}, naive.notify
  naive.notify = function(text) messages[#messages + 1] = text end
  return messages, function() naive.notify = notify end
end

local function open(app)
  app:feed(":")
  app:filter("import")
  app:feed("<CR>")
end

-- Replace the host call, so each case decides how the attachment ends.
local function attaching(run)
  local create, calls = naive.sessions.create, {}
  naive.sessions.create = function(opts, done)
    calls[#calls + 1] = opts
    done(run(opts))
  end
  return calls, function() naive.sessions.create = create end
end

t.describe("Import", function()
  t.it("loads every bundled source", function()
    local names = {}
    for i, entry in ipairs(import.sources) do names[i] = entry.name end
    t.eq({ "T3 Code", "Codex", "Claude Code", "OpenCode" }, names)
  end)

  t.it("prefers the first source and leaves out hidden, unknown and unplaced conversations", function(app)
    import.sources = {
      source("T3 Code", { item("a", { title = "Named", updated = 5 }), item("child", { hidden = true }) }),
      source("Codex", {
        item("a"), item("child"), item("b", { updated = 9, title = "  \n" }),
        item("other", { backend = "unknown" }), { backend = "codex", id = "nowhere" },
      }),
    }
    open(app)
    local dialog = app:dialog()
    local text = table.concat(dialog.rows, "\n")
    assert(text:find("Untitled.-Codex · b.-Named.-T3 Code · Codex · a"), text)
    assert(not text:find("child") and not text:find("other"), text)
  end)

  t.it("lists settled conversations last and keeps every stage", function(app)
    import.sources = { source("T3 Code", {
      item("done", { updated = 9, stage = "settled" }), item("open"), item("check", { updated = 5, stage = "review" }),
    }) }
    local _, restore = attaching(function(opts) return { id = opts.native_id } end)
    local set_stage, stages = naive.sessions.set_stage, {}
    naive.sessions.set_stage = function(id, stage) stages[#stages + 1] = { id, stage } end
    open(app)
    local text = table.concat(app:dialog().rows, "\n")
    assert(text:find("Chat open.-Chat check.-review.-Chat done.-settled"), text)
    for _, key in ipairs({ "<C-x>", "<Tab>", "<C-x>", "<Tab>", "<C-x>", "<CR>" }) do app:feed(key) end
    restore()
    naive.sessions.set_stage = set_stage
    t.eq({ { "check", "review" }, { "done", "settled" } }, stages)
  end)

  t.it("reports a source that failed and ignores one that is not installed", function(app)
    import.sources = {
      source("Broken", nil, "timed out"),
      source("Missing", nil, "No such file or directory (os error 2)"),
      source("Codex", { item("a") }),
    }
    open(app)
    t.eq("Could not list sessions from Broken", app:notice())
    assert(table.concat(app:dialog().rows, "\n"):find("Chat a"))
  end)

  t.it("focuses one conversation and falls back to its project", function(app)
    import.sources = { source("T3 Code", { item("a", { project = "/work/repo", updated = os.time() }) }) }
    local calls, restore = attaching(function(opts)
      if opts.cwd == "/work/a" then return nil, "missing" end
      return { id = 1 }
    end)
    open(app)
    local messages, stop = notices()
    app:feed("<CR>")
    restore()
    stop()
    t.eq(nil, app:dialog())
    t.eq({ "/work/a", "/work/repo" }, { calls[1].cwd, calls[2].cwd })
    t.eq("a", calls[2].native_id)
    assert(not calls[2].background)
    t.eq({ "Imported from T3 Code", "Recently active · stop it in T3 Code first" }, messages)
  end)

  t.it("imports marked conversations in the background and counts failures", function(app)
    import.sources = { source("Codex", {
      item("a", { updated = 3 }), item("b", { updated = 2 }), item("c", { updated = 1 }),
    }) }
    local calls, restore = attaching(function(opts)
      if opts.native_id == "c" then return nil, "Could not open directory" end
      return { id = 1 }
    end)
    open(app)
    app:feed("<C-x>")
    assert(app:dialog().rows[1]:find("●"))
    local messages, stop = notices()
    for _, key in ipairs({ "<Tab>", "<Tab>", "<C-x>", "<CR>" }) do app:feed(key) end
    restore()
    stop()
    t.eq({ "c", "a" }, { calls[1].native_id, calls[2].native_id })
    assert(calls[1].background and calls[2].background)
    t.eq({ "Imported 1 session", "1 failed · Could not open directory" }, messages)
  end)
end)

t.describe("Import sources", function()
  local function run(name)
    local call
    naive.system = function(argv, opts, finish)
      call = { argv = argv, opts = opts, finish = finish, writes = {} }
      function call:write(text) self.writes[#self.writes + 1] = naive.json.decode(text) end
      function call:close_stdin() self.closed = true end
      return call
    end
    local result = {}
    require("naive.importers." .. name).list(function(items, reason) result.items, result.reason = items, reason end)
    return function() return call end, result
  end

  t.it("follows Codex pages", function()
    local call, result = run("codex")
    local codex = call()
    codex.opts.on_stdout({ '{"id":1,"result":{}}' })
    t.eq("thread/list", codex.writes[3].method)
    codex.opts.on_stdout({ [[{"id":2,"result":{"nextCursor":"next","data":[
      {"id":"a","cwd":"/a","name":null,"preview":"First prompt","updatedAt":7,"parentThreadId":null}]}}]] })
    t.eq("next", codex.writes[4].params.cursor)
    codex.opts.on_stdout({ [[{"id":2,"result":{"nextCursor":null,"data":[
      {"id":"b","cwd":"/b","name":"Name","preview":"","updatedAt":6,"parentThreadId":"a"}]}}]] })
    assert(codex.closed)
    codex.finish({ code = 0 })
    t.eq({
      { backend = "codex", id = "a", cwd = "/a", title = "First prompt", updated = 7, hidden = false },
      { backend = "codex", id = "b", cwd = "/b", title = "Name", updated = 6, hidden = true },
    }, result.items)
  end)

  t.it("reads Claude Code titles and hides scripted sessions", function()
    local call, result = run("claude")
    call().opts.on_stdout({
      "session\ta",
      [[{"type":"user","cwd":"/a","entrypoint":"cli","message":{"content":[{"type":"text","text":"Prompt"}]}}]],
      [[{"type":"ai-title","aiTitle":"Generated"}]],
      [[{"type":"custom-title","customTitle":"Chosen"}]],
      "time\t1970-01-01T00:01:00.000Z",
      "session\tb",
      [[{"type":"user","cwd":"/b","entrypoint":"sdk-cli","message":{"content":"Script"}}]],
    })
    call().finish({ code = 0 })
    local a, b = table.unpack(result.items)
    t.eq({ "a", "/a", "Chosen", false }, { a.id, a.cwd, a.title, a.hidden })
    t.eq(60, a.updated // 1)
    t.eq({ "b", "Script", true }, { b.id, b.title, b.hidden })
  end)

  t.it("pages OpenCode and hides subagents and archived sessions", function()
    local call, result = run("opencode")
    local function session(id, extra, time)
      return ('{"id":"%s","title":"T","location":{"directory":"/w"},"time":{"updated":5000%s}%s}'):format(
        id, time or "", extra or "")
    end
    call().finish({ code = 0, stdout = '{"data":[' .. session("a") .. ',' .. session("b", ',"parentID":"a"')
      .. '],"cursor":{"next":"x="}}' })
    assert(call().argv[4]:find("cursor=x%%3D"))
    call().finish({ code = 0, stdout = '{"data":[' .. session("c", nil, ',"archived":1') .. '],"cursor":{}}' })
    local hidden = {}
    for i, entry in ipairs(result.items) do hidden[i] = entry.hidden end
    t.eq({ false, true, true }, hidden)
    t.eq(5, result.items[1].updated)
  end)

  t.it("stops when OpenCode fails", function()
    local call, result = run("opencode")
    call().finish({ code = 1, stdout = "" })
    t.eq("OpenCode could not list its sessions", result.reason)
  end)

  t.it("maps T3 Code threads to the agent that owns them", function()
    local open_file = io.open
    io.open = function() return { close = function() end } end
    local call, result = run("t3code")
    io.open = open_file
    call().finish({ code = 0, stdout = [[[
      {"driver":"claudeAgent","id":"a","title":"A","worktree":"/tree","root":"/repo","updated":9,"settled":1,"hidden":0},
      {"driver":"antigravity","id":"b","title":"B","worktree":null,"root":"/repo","updated":8,"hidden":0},
      {"driver":"codex","id":"c","title":"C","worktree":null,"root":"/repo","updated":7,"settled":0,"hidden":1}]
    ]] })
    t.eq({
      { backend = "claude", id = "a", title = "A", cwd = "/tree", project = "/repo", updated = 9, stage = "settled", hidden = false },
      { backend = "codex", id = "c", title = "C", cwd = "/repo", project = "/repo", updated = 7, hidden = true },
    }, result.items)
  end)
end)
