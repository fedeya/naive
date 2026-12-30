local t = require("test")
local epic = require("naive.epic")

local function enabled()
  for _, tool in ipairs(naive.tools.list("/work")) do
    if tool.name:find("epic", 1, true) then return true end
  end
  return require("naive.sessions").decorators.epic ~= nil
end
local before = enabled()
epic.setup()

t.it("stays off until setup", function() t.eq({ false, true }, { before, enabled() }) end)

local notes = "# Login\n\n## Plan\n\n- Port tokens\n- Swap middleware\n\n## Decisions\n\n## Open questions\n"

local function files()
  local disk = {}
  epic.directory = "/epics"
  naive.fs.read = function(path) return disk[path] end
  naive.fs.write = function(path, text) disk[path] = text return true end
  naive.fs.mkdir = function() return true end
  return disk
end

local function session(id, parent, status, links)
  return { id = id, uuid = "s" .. id, parent = parent, status = status, provider = "codex",
    title = "Task " .. id, links = links or { ["naive:subagent"] = "spawn" }, cwd = "/work" }
end

local function use(sessions)
  naive.sessions.list = function(opts)
    if opts and opts.id then return { sessions[opts.id] } end
    return sessions
  end
  naive.sessions.turns = function(id) return { { prompt = "Turn " .. id } } end
  naive.sessions.set_link = function(id, key, value) sessions[id].links[key] = value end
end

local function context(target)
  local event = { session = target, text = "Work", context = "Earlier chat" }
  naive.sessions.before_submit:run(event)
  return event.context
end

t.it("edits one section and leaves the rest of the notes alone", function()
  local text = epic.edit(notes, "Decisions", "Opaque\n tokens")
  t.eq(notes:gsub("## Decisions\n", "## Decisions\n\n- Opaque tokens\n"), text)
  text = epic.edit(text, "Decisions", "Keep /v1")
  assert(text:find("- Opaque tokens\n- Keep /v1\n\n## Open questions\n", 1, true), text)
  text = epic.edit(notes, "Plan", "Port the tokens", "Port  tokens")
  assert(text:find("## Plan\n\n- Port the tokens\n- Swap middleware\n", 1, true), text)
  assert(not epic.edit(notes, "Plan", nil, "Swap middleware"):find("Swap"))
  assert(not pcall(epic.edit, notes, "Decisions", nil, "Port tokens"))
end)

t.it("adds a section that the user removed", function()
  t.eq("# Login\n\n## Decisions\n\n- Keep /v1\n", epic.edit("# Login\n", "Decisions", "Keep /v1"))
end)

t.it("splits notes for the view, with questions first", function()
  local function outline(text)
    local found = {}
    for i, part in ipairs(epic.outline(text)) do
      found[i] = { part.name or "", part.items }
      for _, block in ipairs(part.blocks) do table.insert(found[i], (block.item and "- " or "") .. block.text) end
    end
    return found
  end
  t.eq({ { "Plan", 2, "- Port tokens", "- Swap middleware" } }, outline(notes))
  t.eq({}, outline("# Login\n\n## Plan\n"))
  t.eq({
    { "", 0, "Why\n\nNow" }, { "Open questions", 1, "- Keep /v1?" }, { "Plan", 1, "Soon", "- A\n\n- B\n```\n## C\n```", "Later" },
    { "Decisions", 1, "- D" }, { "Links", 0, "[x](y)" },
  }, outline("# Login\n\nWhy\n\nNow\n\n## Decisions\n- D\n\n## Links\n\n[x](y)\n\n## Plan\n\nSoon\n"
    .. "- A\n\n  - B\n  ```\n## C\n  ```\n\nLater\n\n## Open questions\n\n- Keep /v1?\n"))
end)

t.it("keeps open tasks first and counts an open pull request as in review", function()
  local pull = "https://github.com/acme/api/pull/7"
  local function linked(state) return { ["naive:subagent"] = "spawn", [pull] = state } end
  local sessions = {
    session(1, nil, "done", { ["epic:notes"] = "a" }), session(2, 1, "done"), session(3, 1, "interrupted"),
    session(4, 1, "working"), session(5, 1, "done", linked("open")), session(6, 1, "error"),
    session(7, 1, "done", linked("merged")), session(8, 1, "needs_input"), session(9, 1, "done", linked("open")),
  }
  sessions[2].updated_at, sessions[9].stage = 5, "settled"
  local function ids(tasks)
    local found = {}
    for i, task in ipairs(tasks) do found[i] = task.session.id end
    return found
  end
  local open, finished = epic.split(epic.tasks(sessions, 1))
  t.eq({ 8, 6, 5, 4 }, ids(open))
  t.eq({ 2, 9, 7, 3 }, ids(finished))
end)

t.it("finds the epic of nested tasks and leaves side chats out", function()
  local sessions = {
    session(1, nil, "done", { ["epic:notes"] = "a" }), session(2, 1, "done"), session(3, 1, "needs_input"),
    session(4, 2, "working"), session(5, 1, "done", {}), session(6, nil, "done", {}),
  }
  local coordinator, id = epic.find(sessions, 4)
  t.eq({ 1, "a" }, { coordinator.id, id })
  t.eq(nil, epic.find(sessions, 6))
  t.eq(nil, epic.find(sessions, 5))
  local found = {}
  for i, task in ipairs(epic.tasks(sessions, 1)) do found[i] = { task.session.id, task.state } end
  t.eq({ { 2, "done" }, { 4, "working" }, { 3, "waiting" } }, found)
end)

t.it("shares notes with tasks through tools and their first prompt", function()
  local disk = files()
  disk["/epics/a.md"] = notes
  local sessions = { session(1, nil, "working", { ["epic:notes"] = "a" }), session(2, 1, "new"), session(3, nil, "new", {}) }
  use(sessions)
  local function call(id, name, args) return naive.tools.call(sessions[id], nil, name, args) end
  call(2, "update_epic", { section = "Decisions", add = "Opaque tokens" })
  local result = call(1, "read_epic", {})
  assert(result.notes:find("- Opaque tokens", 1, true))
  t.eq({ "s2", "codex", nil }, { result.tasks[1].session_id, result.tasks[1].agent, result.tasks[1].model })
  sessions[2].options = { { id = "reasoning", value = "high" }, { id = "model", value = "gpt-6", label = "GPT-6" } }
  t.eq("gpt-6", call(1, "read_epic", {}).tasks[1].model)
  t.eq(epic.staffing(), call(1, "read_epic", { full = true }).staffing)
  t.eq(nil, call(2, "read_epic", { full = true }).staffing)
  for _, args in ipairs({ { section = "Plan" }, { section = "Other", add = "A" }, { section = "Plan", add = " " },
    { section = "Plan", add = "A", path = "/etc" }, { section = "Plan", add = ("é"):rep(241) },
    { section = "Open questions", add = "Review of #12: hold, two tests fail" } }) do
    assert(not pcall(call, 1, "update_epic", args), naive.json.encode(args))
  end
  call(2, "update_epic", { section = "Open questions", add = "Drop /v1?", blocks = "API migration", recommendation = "Keep /v1" })
  call(2, "update_epic", { section = "Plan", add = ("é"):rep(240) })
  disk["/epics/a.md"] = disk["/epics/a.md"]:gsub("Port tokens", ("x"):rep(500))
  call(2, "update_epic", { section = "Plan", remove = ("x"):rep(500) })
  assert(not pcall(call, 3, "read_epic", {}))

  local text = context(sessions[2])
  assert(text:find("^Earlier chat\n\n") and text:find("> - Opaque tokens", 1, true), text)
  assert(text:find("call watch_pull_request", 1, true), text)
  naive.tools.remove("watch_pull_request")
  assert(not context(sessions[2]):find("watch_pull_request", 1, true))
  t.eq("Earlier chat", context(sessions[3]))
  epic.context_bytes = 40
  disk["/epics/a.md"] = ("é"):rep(100)
  text = context(sessions[2])
  assert(utf8.len(text) and text:find("truncated", 1, true), text)
end)

t.it("keeps repeat reads small and recovers past owners and notes on demand", function()
  local disk = files()
  disk["/epics/a.md"] = notes
  local sessions = { session(1, nil, "working", { ["epic:notes"] = "a" }), session(2, 1, "done") }
  sessions[2].links["https://github.com/example/api/pull/1"] = "open"
  for i = 3, 56 do sessions[i] = session(i, 1, "done") end
  use(sessions)
  local function read(args) return naive.tools.call(sessions[1], nil, "read_epic", args or {}) end
  local full = read({ full = true })
  t.eq(55, #full.tasks)
  t.eq("s56", full.tasks[55].session_id)
  local small = read()
  t.eq(54, small.omitted)
  t.eq("review", small.tasks[1].state)
  assert(not small.notes and not small.changes and not small.staffing)
  assert(#naive.json.encode(small) * 10 < #naive.json.encode(full))
  disk["/epics/a.md"] = epic.edit(notes, "Decisions", "Keep /v1")
  t.eq("- Decisions: Keep /v1", read().changes)
  t.eq(nil, read().changes)
  t.eq(disk["/epics/a.md"], read({ full = true }).notes)
  assert(not pcall(read, { full = "true" }))
  assert(not pcall(read, { bad = true }))
end)

t.it("counts reported turn usage and distinct PRs only within the epic", function()
  local lead = session(1, nil, "working", { ["epic:notes"] = "a", ["naive:epic:started"] = "100" })
  local sessions = { lead, session(2, 1, "done"), session(3, 2, "working"), session(4, 1, "done", {}) }
  use(sessions)
  local function measure()
    local delivery, tokens, pulls = epic.metrics(lead, epic.tasks(sessions, 1))
    return { delivery, tokens }, pulls
  end
  local clock <close> = t.stub(naive, { defer = function(_, callback) callback() end })
  t.eq({ "", "" }, (measure()))
  for _, id in ipairs({ 1, 2, 2, 3, 4 }) do
    naive.sessions.events.signal:emit({ session = sessions[id], data = { kind = "token_usage", tokens = 400 } })
  end
  t.eq(nil, sessions[4].links["naive:epic:tokens"])
  local url = "https://github.com/example/api/pull/1"
  sessions[2].links[url], sessions[3].links[url] = "merged", "open"
  naive.g.github = false
  require("naive.github").linked:emit({ session_id = 3, url = url })
  assert(lead.links["naive:epic:first_pr"])
  lead.links["naive:epic:first_pr"] = "230"
  require("naive.github").linked:emit({ session_id = 2, url = url })
  t.eq({ "1 PR · 1 merged · first link 2m", "1.6k tokens · 400 coordinator" }, (measure()))
  lead.links["https://github.com/EXAMPLE/api/pull/1"] = "linked"
  lead.links["https://github.com/example/web/pull/1"] = "open"
  lead.links["https://github.com/example/web/pull/2"] = "unlinked"
  local _, pulls = measure()
  t.eq(2, #pulls)
  t.eq("#1 open", pulls[1].label)
  t.eq("#1 merged", pulls[2].label)
  t.eq(url, pulls[2].url)
end)

t.it("tells a session what changed in the notes since it last saw them", function()
  local disk = files()
  disk["/epics/a.md"] = notes
  local sessions = { session(1, nil, "done", { ["epic:notes"] = "a" }), session(2, 1, "done"), session(3, 1, "new") }
  sessions[1].saved, sessions[2].saved = true, true
  use(sessions)
  local function news(id)
    return (context(sessions[id]):gsub("^Earlier chat\n*", ""):gsub("^The notes of this epic changed[^\n]*\n", ""))
  end
  local function update(id, section, add, remove)
    naive.tools.call(sessions[id], nil, "update_epic", { section = section, add = add, remove = remove })
  end
  t.eq({ "", "" }, { news(1), news(2) })
  t.eq("", news(2))
  update(1, "Decisions", "Opaque tokens")
  update(1, "Plan", nil, "Port tokens")
  t.eq("", news(1))
  t.eq("- Decisions: Opaque tokens\n- 1 earlier note was changed or removed. Call read_epic with full=true if you relied on the old notes.", news(2))
  t.eq("", news(2))
  disk["/epics/a.md"] = disk["/epics/a.md"]:gsub("Swap middleware", "Swap  it\n  soon")
  naive.tools.call(sessions[2], nil, "update_epic", {
    section = "Open questions", add = "Keep /v1?", blocks = "API migration", recommendation = "Keep /v1",
  })
  t.eq("- Plan: Swap it soon\n- 1 earlier note was changed or removed. Call read_epic with full=true if you relied on the old notes.", news(2))
  assert(news(1):find("^%- Open questions: Keep /v1%?\n%- Plan: Swap it soon\n"))
  update(1, "Decisions", "Keep /v1")
  naive.tools.call(sessions[2], nil, "read_epic", {})
  t.eq("", news(2))
  assert(news(3):find("> - Keep /v1", 1, true))
  sessions[3].saved = true
  t.eq("", news(3))
  disk["/epics/a.md"] = "# Login\n"
  assert(news(2):find("^%- 4 earlier notes were"), news(2))
  t.eq("", news(2))
  disk["/epics/a.md"] = notes
  local event = { session = sessions[2], text = "Work", cancelled = true }
  local before = sessions[2].links["naive:epic:known"]
  naive.sessions.before_submit:run(event)
  t.eq({ nil, before }, { event.context, sessions[2].links["naive:epic:known"] })
end)

t.it("tells running tasks at once about a new decision", function()
  local disk = files()
  disk["/epics/a.md"] = notes
  local sessions = { session(1, nil, "working", { ["epic:notes"] = "a" }) }
  for id = 2, 6 do
    sessions[id] = session(id, 1, "working", { ["naive:subagent"] = "spawn", ["naive:report"] = "pending" })
    sessions[id].busy, sessions[id].steerable, sessions[id].saved = true, true, true
  end
  sessions[4].busy = false
  sessions[5].links["naive:report"] = "stopped"
  sessions[6].steerable = false
  use(sessions)
  for _, target in ipairs(sessions) do context(target) end
  local timer, sent = nil, {}
  naive.defer = function(_, fn) timer = fn end
  local fail
  require("naive.delegation").send = function(ctx, args)
    assert(args.session_id ~= fail, "Not now")
    sent[#sent + 1] = { ctx.session, args.session_id, args.message:match("\n(.*)$") }
  end
  local function update(id, section, add)
    naive.tools.call(sessions[id], nil, "update_epic", { section = section, add = add })
  end
  update(1, "Plan", "Write docs")
  t.eq(nil, timer)
  update(2, "Decisions", "Opaque tokens")
  update(2, "Decisions", "Keep /v1")
  timer()
  t.eq({ { 1, "s3", "- Decisions: Opaque tokens\n- Decisions: Keep /v1" } }, sent)
  t.eq("- Plan: Write docs", context(sessions[3]):match("last saw them:\n(.*)$"))
  assert(context(sessions[4]):find("- Decisions: Keep /v1", 1, true))
  sent, fail = {}, "s3"
  update(1, "Decisions", "Drop cookies")
  timer()
  t.eq({ { 1, "s2", "- Decisions: Drop cookies" } }, sent)
  assert(context(sessions[3]):find("- Decisions: Drop cookies", 1, true))
end)

t.it("instructs the coordinator and offers an epic elsewhere", function()
  local agents = { "claude", "codex", "opencode" }
  naive.backends.list = function() return { "opencode", "codex", "claude" } end
  local function text(links)
    local coordinator = session(1, nil, "new", links)
    coordinator.cwd = "/work"
    local _, instructions = naive.tools.describe(coordinator)
    return instructions
  end
  assert(text({ ["epic:notes"] = "a" }):find(epic.coordinator, 1, true))
  assert(text({ ["epic:notes"] = "a" }):find("This workspace has " .. table.concat(agents, ", "), 1, true))
  assert(not text({ ["epic:notes"] = "a" }):find("which come first", 1, true))
  epic.setup({ preferences = "- Reviews: claude" })
  assert(text({ ["epic:notes"] = "a" }):find("which come first:\n- Reviews: claude", 1, true))
  assert(not text({}):find(epic.coordinator, 1, true) and text({}):find(epic.offer, 1, true))
  assert(not text({ ["naive:subagent"] = "spawn" }):find(epic.offer, 1, true))
end)

t.it("takes options through setup and tells agents about them", function()
  for _, opts in ipairs({ { model = "opus" }, { preferences = { "opus" } }, { item_chars = 10, other = 1 } }) do
    assert(not pcall(epic.setup, opts), naive.json.encode(opts))
  end
  t.eq(240, epic.item_chars)
  epic.setup()
  epic.setup({ item_chars = 80, sections = { "Plan", "Decisions", "Open questions", "Risks" } })
  local found
  for _, tool in ipairs(naive.tools.list("/work")) do
    if tool.name == "update_epic" then found = tool.inputSchema.properties end
  end
  assert(found.add.description:find("at most 80 characters", 1, true), found.add.description)
  t.eq("Risks", found.section.enum[4])
end)

t.it("rejects URIs that leave the notes directory", function()
  assert(not pcall(epic.path, "../../secret"))
  assert(not pcall(naive.resources.get_or_create, { uri = "epic://../secret" }))
end)

t.it("turns a conversation into an epic with what it already settled", function()
  local disk = files()
  local sessions = { session(1, nil, "working", {}), session(2, 1, "done"), session(3, nil, "working", {}) }
  use(sessions)
  local function start(id, args) return naive.tools.call(sessions[id], nil, "start_epic", args) end
  for _, args in ipairs({ {}, { title = " " }, { title = "A", other = "B" }, { title = "A", items = "B" },
    { title = "A", items = { { section = "Other", text = "B" } } }, { title = "A", items = { { section = "Plan" } } },
    { title = "A", items = { { section = "Open questions", text = "Left for later" } } },
    { title = "A", items = { { section = "Open questions", text = "Progress update?" } } } }) do
    assert(not pcall(start, 3, args), naive.json.encode(args))
  end
  t.eq(nil, next(disk))
  t.eq(nil, next(sessions[3].links))

  local result = start(1, { title = "Move login", items = {
    { section = "Plan", text = "Port tokens" }, { section = "Decisions", text = "Keep /v1" },
    { section = "Plan", text = "Test expiry" },
  } })
  local text = "# Move login\n\n## Plan\n\n- Port tokens\n- Test expiry\n\n## Decisions\n\n- Keep /v1\n\n## Open questions\n"
  t.eq(text, result.notes)
  t.eq(table.concat({ epic.coordinator, epic.watch.coordinator, epic.staffing() }, "\n\n"), result.instructions)
  t.eq(text, disk["/epics/" .. sessions[1].links["epic:notes"] .. ".md"])
  t.eq("s2", naive.tools.call(sessions[1], nil, "read_epic", { full = true }).tasks[1].session_id)
  assert(not pcall(start, 1, { title = "Again" }))
  assert(not pcall(start, 2, { title = "Nested" }))
end)

t.it("marks the coordinator and counts its tasks", function()
  local sessions = { session(1, nil, "done", { ["epic:notes"] = "a" }), session(2, 1, "done"), session(3, 1, "needs_input") }
  local decorate = require("naive.sessions").decorators.epic
  t.eq("1/2", decorate(sessions[1], sessions).detail)
  t.eq(nil, decorate(sessions[2], sessions))
  t.eq(nil, decorate(sessions[1], { sessions[1] }).detail)
end)

t.it("explains how to start without a session", function(app)
  local disk = files()
  for command, notice in pairs({ epics = "No epics yet", ["epic Move login"] = "Open a session" }) do
    app:feed(":")
    app:filter(command)
    app:feed("<CR>")
    assert(app:notice():find(notice, 1, true), app:notice())
  end
  t.eq(nil, next(disk))
end)

t.it("counts only verified plan items and leaves older plans unestimated", function()
  t.eq(nil, epic.progress(epic.outline(notes)))
  local outline = epic.outline("# Film\n## Plan\n- [x] Camera\n- [!] Water\n- [~] Rain\n- Audio\n## Decisions\n- [x] Noise")
  t.eq("1/4 deliverables · 3 left · 1 active · 1 blocked", epic.progress(outline))
end)

t.it("keeps the original requester across retries and drops the link on resolution", function()
  local disk = files()
  disk["/epics/a.md"] = notes
  local sessions = { session(1, nil, "working", { ["epic:notes"] = "a" }), session(2, 1, "working") }
  use(sessions)
  for _, section in ipairs({ "Open questions", "Reviews" }) do
    local text = "Check the [capture](out/demo.mp4)?"
    local key = epic.request_key(section, text)
    local function update(id, add, remove, options)
      local decision = section == "Open questions" and add
      return naive.tools.call(sessions[id], nil, "update_epic", {
        section=section, add=add, remove=remove, options=options,
        blocks=decision and "Final cut" or nil, recommendation=decision and "Keep" or nil,
      }).updated
    end
    local choices = { "Keep", "Replace" }
    assert(not pcall(update, 2, text, nil, { "Keep", "keep" }))
    if section == "Reviews" then assert(not pcall(update, 2, text, nil, choices)) end
    local options = section == "Open questions" and choices or nil
    assert(update(2, text, nil, options))
    assert(not update(1, "  "..text))
    t.eq({uuid="s2",anchor=epic.anchor("Turn 2"),options=options,
      blocks=options and "Final cut",recommendation=options and "Keep"},naive.json.decode(sessions[1].links[key]))
    assert(update(2, nil, text))
    t.eq(nil,sessions[1].links[key])
    assert(not disk["/epics/a.md"]:find(text,1,true))
  end
end)

t.it("requires a blocked outcome and a recommendation only for new user decisions", function()
  local disk = files()
  disk["/epics/a.md"] = notes
  local lead = session(1, nil, "working", { ["epic:notes"] = "a" })
  use({ lead })
  local function update(args)
    args.section = args.section or "Open questions"
    return naive.tools.call(lead, nil, "update_epic", args)
  end
  for _, args in ipairs({
    { add = "Done. Thoughts?" },
    { add = "Keep /v1?", blocks = "Release" },
    { add = "Keep /v1?", recommendation = "Keep" },
    { add = "Keep /v1?", blocks = " ", recommendation = "Keep" },
    { add = "Keep /v1?", blocks = "Release", recommendation = " " },
    { add = "Status update für heute", blocks = "Release", recommendation = "Keep" },
    { add = "Keep /v1?", blocks = "Release", recommendation = "Wait", options = { "Keep", "Drop" } },
    { section = "Reviews", add = "Check video", blocks = "Release", recommendation = "Keep" },
  }) do
    assert(not pcall(update, args), naive.json.encode(args))
    t.eq(notes, disk["/epics/a.md"])
  end
  local question = "Keep /v1?"
  assert(update({add=question,blocks="Release",recommendation="Keep it for one release"}).updated)
  local key = epic.request_key(epic.questions, question)
  assert(not pcall(update, {add="Update?",remove=question}))
  t.eq("Release", naive.json.decode(lead.links[key]).blocks)
  assert(update({remove=question}).updated)
  t.eq(nil, lead.links[key])
end)
