local t = require("test")

local function fixture()
  local function session(id, root)
    return {
      id = id, uuid = ("%08x-0000-0000-0000-000000000000"):format(id),
      root = root, project = "same-name", cwd = root .. "/worktree-" .. id, updated_at = id, visited = id,
      links = {}, preview = "unsent draft", title = "Task " .. id, provider = "codex",
    }
  end
  local sessions = { session(1, "/one"), session(2, "/two"), session(3, "/one") }
  local turns = {
    { prompt = "¿Cómo?", status = "done", items = {
      { kind = "thinking", text = "hidden" }, { kind = "command", text = "hidden" },
      { kind = "prompt", status = "completed", text = "also this" },
      { kind = "message", text = "Décision [42]" },
    } },
    { prompt = "latest", status = "done", items = {} },
  }
  naive.sessions.search = function(_, _, done) return done({ matches = {} }) end
  naive.sessions.list = t.session_list(sessions)
  naive.sessions.turns = function(id, opts)
    local rows = {}
    if id ~= 3 then return rows end
    local last = opts.through or #turns
    for i = math.max(1, last - opts.last + 1), last do
      turns[i].index = i
      rows[#rows + 1] = turns[i]
    end
    return rows
  end
  return function(name, args) return naive.tools.call(sessions[1], nil, name, args) end, sessions, turns
end

t.it("scopes session pages by caller root and never returns the draft preview", function()
  local call, sessions = fixture()
  local first = call("list_sessions", { limit = 1 })
  t.eq(1, first.next_offset)
  t.eq(sessions[3].uuid, first.sessions[1].session_id)
  assert(not naive.json.encode(first):find("unsent"))
  local second = call("list_sessions", { offset = first.next_offset })
  assert(second.sessions[1].current and not second.next_offset)
  t.eq(3, #call("list_sessions", { all_projects = true }).sessions)
  assert(not pcall(call, "read_session", { session_id = sessions[2].uuid }))
  t.eq(0, #call("read_session", { session_id = sessions[2].uuid, all_projects = true }).turns)
  assert(not pcall(call, "list_sessions", { all_projects = 1 }))
  assert(not pcall(call, "list_sessions", { limit = 0 }))
  assert(not pcall(call, "search_sessions", { query = " " }))
  assert(not pcall(call, "search_sessions", { query = "x", cursor = "bad" }))
end)

t.it("finds literal chat text and reads the matching turn without reasoning or tools", function()
  local call, sessions = fixture()
  local row = call("search_sessions", { query = "DÉCISION [42]" }).sessions[1]
  t.eq(1, row.offset)
  t.eq("chat", row.match)
  local args = { session_id = sessions[3].uuid, limit = 1 }
  local latest = call("read_session", args)
  t.eq(row.offset, latest.next_offset)
  args.offset = latest.next_offset
  local older = call("read_session", args)
  t.eq("User: ¿Cómo?\nUser: also this\nAssistant: Décision [42]", older.turns[1].text)
  assert(not older.next_offset)
  t.eq(0, #call("search_sessions", { query = "hidden" }).sessions)
  t.eq(0, #call("search_sessions", { query = "unsent" }).sessions)
end)

t.it("searches titles, branches and linked pull requests", function()
  local call, sessions = fixture()
  io.open = function(path)
    local files = { ["/one/worktree-3/.git"] = "gitdir: ../repo", ["/one/worktree-3/../repo/HEAD"] = "ref: refs/heads/fix/render\n" }
    if files[path] then return setmetatable({ read = function() return files[path] end }, { __close = function() end }) end
  end
  t.eq(1, #call("list_sessions", { branch = "fix/render" }).sessions)
  t.eq(0, #call("search_sessions", { branch = "main", query = "task" }).sessions)
  sessions[3].links["https://github.com/example/test/pull/98"] = "open"
  for query, field in pairs({ ["#98"] = "pull_request", ["fix/render"] = "branch", ["task 3"] = "title" }) do
    t.eq(field, call("search_sessions", { query = query }).sessions[1].match)
  end
end)

t.it("continues a bounded search through older chat pages", function()
  local call, _, turns = fixture()
  for i = 3, 40 do turns[i] = { prompt = "newer", items = {} } end
  local first = call("search_sessions", { query = "also this" })
  t.eq(0, #first.sessions)
  local second = call("search_sessions", { query = "also this", cursor = assert(first.next_cursor) })
  t.eq(39, second.sessions[1].offset)
  assert(not second.next_cursor)
end)

t.it("searches beyond a saved session's first page and reports missing histories", function()
  local call, sessions, turns = fixture()
  local read = naive.sessions.turns
  naive.sessions.turns = function() end
  naive.sessions.load = function(_, done)
    sessions[3].has_older = true
    naive.sessions.turns = read
    return done()
  end
  naive.sessions.load_older = function(id, limit, done)
    t.eq(3, id)
    for _ = 1, limit do table.insert(turns, 1, { prompt = "older", items = {} }) end
    if #turns == 8 then turns[1].prompt = "past decision" end
    return done(true, #turns < 8)
  end
  local result = call("search_sessions", { query = "past decision" })
  t.eq(7, result.sessions[1].offset)
  naive.sessions.turns = function() end
  naive.sessions.load = function(_, done) return done() end
  t.eq(1, call("search_sessions", { query = "absent" }).unavailable)
end)

t.it("selects one project by root or unique name before paging and reading history", function()
  local call, sessions = fixture()
  assert(not pcall(call, "list_sessions", { project = "same-name" }))
  assert(not pcall(call, "list_sessions", { project = "/one", all_projects = true }))
  t.eq(0, #call("list_sessions", { project = "unknown" }).sessions)
  t.eq(2, #call("list_sessions", { project = "/one" }).sessions)
  sessions[2].project, sessions[2].provider, sessions[2].status = "other", "claude", "working"
  local rows = call("list_sessions", { project = "other", backend = "claude", status = "working", limit = 1 })
  t.eq(sessions[2].uuid, rows.sessions[1].session_id)
  assert(not rows.next_offset)
  t.eq(0, #call("list_sessions", { project = "other", backend = "codex" }).sessions)
  t.eq(0, #call("list_sessions", { project = "other", status = "done" }).sessions)
  local row = call("search_sessions", { project = "/two", query = "task" }).sessions[1]
  t.eq("/two", row.root)
  t.eq(0, #call("read_session", { project = "other", session_id = row.session_id }).turns)
  assert(not pcall(call, "read_session", { project = "/one", session_id = row.session_id }))
end)

t.it("caps oversized session and turn requests and continues from the returned offset", function()
  local call, sessions, turns = fixture()
  for id = 4, 53 do
    sessions[id] = { id = id, uuid = tostring(id), root = "/one", cwd = "/one", updated_at = id, links = {} }
  end
  local first = call("list_sessions", { limit = 200 })
  t.eq(50, #first.sessions)
  t.eq(50, first.next_offset)
  t.eq(2, #call("list_sessions", { limit = 200, offset = first.next_offset }).sessions)
  for i = 3, 12 do turns[i] = { prompt = tostring(i), status = "done", items = {} } end
  local args = { session_id = sessions[3].uuid, limit = 20 }
  local recent = call("read_session", args)
  t.eq(10, #recent.turns)
  t.eq(10, recent.next_offset)
  args.offset = recent.next_offset
  t.eq(2, #call("read_session", args).turns)
end)

t.it("uses verified complete local hits directly and still prefers session metadata", function()
  local call, sessions = fixture()
  naive.sessions.search = function(query, opts, done)
    t.eq({ sessions[3].uuid }, opts.sessions)
    return done({ matches = {
      { uuid = sessions[3].uuid, snippet = "Quoted " .. query, history_complete = true, offset = query == "direct" and 47 or 0 },
    } })
  end
  naive.sessions.turns = function() error("unexpected history scan") end
  t.eq(0, call("search_sessions", { query = "latest" }).sessions[1].offset)
  local hit = call("search_sessions", { query = "direct", cursor = sessions[3].uuid .. ":47" }).sessions[1]
  t.eq("Quoted direct", hit.snippet)
  t.eq(47, hit.offset)
  t.eq("title", call("search_sessions", { query = "task" }).sessions[1].match)
end)

t.it("checks only newer turns for a literal substring before using the indexed hit", function()
  local call, sessions, turns = fixture()
  turns[1].prompt = "foo"
  naive.sessions.search = function(_, _, done)
    return done({ matches = {
      { uuid = sessions[3].uuid, snippet = "foo", history_complete = true, offset = 1 },
    } })
  end
  local read = naive.sessions.turns
  naive.sessions.turns = function(id, opts)
    if opts.through then
      t.eq(2, opts.through)
      t.eq(1, opts.last)
    end
    return read(id, opts)
  end
  turns[2].prompt = "barfoobaz"
  local row = call("search_sessions", { query = "foo" }).sessions[1]
  t.eq(0, row.offset)
  t.eq("barfoobaz", row.snippet)
  turns[2].prompt = "different"
  t.eq(1, call("search_sessions", { query = "foo" }).sessions[1].offset)
end)

t.it("scans pages for incomplete, nonliteral, missing and failed index results", function()
  local call, sessions = fixture()
  for _, mode in ipairs({ "incomplete", "nonliteral", "missing", "failed", "remote" }) do
    sessions[3].host = mode == "remote" and "other" or nil
    naive.sessions.search = function(_, _, done)
      assert(mode ~= "remote")
      if mode == "failed" then return done(nil, "unavailable") end
      local hit = { uuid = sessions[3].uuid, history_complete = mode ~= "incomplete", offset = 99,
        snippet = mode == "nonliteral" and "decision" or "écisi" }
      return done({ matches = mode == "missing" and {} or { hit } })
    end
    local row = call("search_sessions", { query = "écisi" }).sessions[1]
    t.eq("Décision [42]", row.snippet)
    t.eq(1, row.offset)
  end
end)

t.it("continues from a result limit across projects", function()
  local call = fixture()
  local first = call("search_sessions", { query = "task", all_projects = true, limit = 1 })
  t.eq(1, #first.sessions)
  local next = call("search_sessions", { query = "task", all_projects = true, cursor = assert(first.next_cursor) })
  t.eq("Task 2", next.sessions[1].title)
end)

t.it("keeps a verified literal hit if the newer history page is unavailable", function()
  local call, sessions = fixture()
  naive.sessions.search = function(_, _, done)
    return done({ matches = {
      { uuid = sessions[3].uuid, snippet = "saved answer", history_complete = true, offset = 2 },
    } })
  end
  naive.sessions.turns = function() end
  naive.sessions.load = function(_, done) return done() end
  local result = call("search_sessions", { query = "answer" })
  t.eq(0, result.unavailable)
  t.eq("saved answer", result.sessions[1].snippet)
  t.eq(2, result.sessions[1].offset)
  local past = call("search_sessions", { query = "answer", cursor = sessions[3].uuid .. ":3" })
  t.eq(1, past.unavailable)
  t.eq(0, #past.sessions)
end)

t.it("lists open and discovered projects with filtering and paging", function()
  local call = fixture()
  local projects = require("naive.projects")
  local orig_list = projects.list
  local orig_wait = naive.tools.wait
  local orig_defer = naive.defer
  local deferred = {}
  naive.defer = function(_, fn) deferred[#deferred + 1] = fn end
  naive.tools.wait = function(_, fn)
    local queue = deferred
    deferred = {}
    for _, run in ipairs(queue) do run() end
    return fn()
  end
  projects.list = function(done)
    done({
      { name = "one", path = "/one", open = true },
      { name = "two", path = "/two", open = true },
      { name = "alpha", path = "/code/alpha", open = false },
    })
  end
  local ok, err = pcall(function()
    local all = call("list_projects", { limit = 2 })
    t.eq({ 3, 2, 2 }, { all.total, #all.projects, all.next_offset })
    t.eq({ true, true }, { all.projects[1].current, all.projects[1].open })
    t.eq(false, all.projects[2].current)
    local page2 = call("list_projects", { limit = 2, offset = all.next_offset })
    t.eq({ "alpha", false, nil }, { page2.projects[1].name, page2.projects[1].open, page2.next_offset })
    local filtered = call("list_projects", { query = "ALP" })
    t.eq({ 1, "/code/alpha" }, { filtered.total, filtered.projects[1].path })
    local open = call("list_projects", { open_only = true })
    t.eq(2, open.total)
    assert(not pcall(call, "list_projects", { limit = 0 }))
    assert(not pcall(call, "list_projects", { query = "   " }))
  end)
  projects.list, naive.tools.wait, naive.defer = orig_list, orig_wait, orig_defer
  assert(ok, err)
end)
