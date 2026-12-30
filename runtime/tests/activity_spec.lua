local t = require("test")
local schedules = require("naive.schedules")
local activity = require("naive.waits.activity")
local api = require("naive.review.api")
local tools = require("naive.tools")

local url = "https://github.com/acme/api/pull/7"

local function pull(checks, rollup, fields)
  local value = {
    state = "OPEN", mergeable = "MERGEABLE", headRefOid = "aaaaaaa1",
    commits = { nodes = { { commit = {
      oid = "aaaaaaa1", statusCheckRollup = rollup and { state = rollup, contexts = { nodes = checks } } or nil,
    } } } },
  }
  for key, field in pairs(fields or {}) do value[key] = field end
  return value
end
local function push(value, oid)
  value.headRefOid, value.commits.nodes[1].commit.oid = oid, oid
  return value
end
local function comment(login, role, at, body)
  return { author = { login = login }, authorAssociation = role, createdAt = at, body = body, url = url .. "#c" }
end
local function comments(...) return pull({}, nil, { comments = { nodes = { ... } } }) end
local red = { { name = "test", conclusion = "FAILURE", url = "https://ci/1" }, { name = "lint", conclusion = "SUCCESS" } }
local start = { since = "2026-03-02T12:00:00Z" }

t.it("reports each failed check once per commit", function()
  local state, wake = activity.compare(start, pull(red, "PENDING"), "me")
  assert(wake.text:find("- test https://ci/1", 1, true) and not wake.text:find("lint", 1, true), wake.text)
  t.eq({ "checks failed", false }, { wake.label, wake.final })
  t.eq(nil, start.head)
  state, wake = activity.compare(state, pull(red, "FAILURE"), "me")
  t.eq(nil, wake)
  state, wake = activity.compare(state, pull({ red[1], { name = "lint", conclusion = "ERROR" } }, "FAILURE"), "me")
  assert(wake.text:find("- lint\n", 1, true) and not wake.text:find("- test", 1, true), wake.text)
  t.eq(1, state.fixes)
  state = activity.compare(state, pull({ { name = "test" } }, "PENDING"), "me")
  state, wake = activity.compare(state, pull(red, "FAILURE"), "me")
  t.eq({ "checks failed", 1 }, { wake.label, state.fixes })
  local many = pull({ red[2] }, "FAILURE")
  local rollup = many.commits.nodes[1].commit.statusCheckRollup
  rollup.contexts.totalCount, rollup.rest = 201, { nodes = { red[1], red[1], red[2] } }
  assert(select(2, activity.compare(start, many, "me")).text:find(":\n- test https://ci/1\nFind", 1, true))
  rollup.rest = { nodes = {} }
  state, wake = activity.compare(start, many, "me")
  assert(wake.text:find("- one of 201 checks\n", 1, true), wake.text)
  t.eq(nil, select(2, activity.compare(state, many, "me")))
  t.eq(nil, select(2, activity.compare(start, pull({ { name = "test", conclusion = "CANCELLED" } }, "FAILURE"), "me")))
end)

t.it("says that checks passed after a second look at the same commit", function()
  local green = pull({ red[2] }, "SUCCESS")
  local state, wake = activity.compare(start, green, "me")
  t.eq(nil, wake)
  state = activity.compare(state, pull({ red[2] }, "PENDING"), "me")
  state, wake = activity.compare(state, green, "me")
  t.eq(nil, wake)
  state, wake = activity.compare(state, green, "me")
  t.eq({ "checks passed", true }, { wake.label, wake.final })
  state, wake = activity.compare(state, green, "me")
  t.eq(nil, wake)
  local stale = pull({ red[2] }, "SUCCESS", { headRefOid = "bbbbbbb2" })
  for _ = 1, 3 do
    state, wake = activity.compare(state, stale, "me")
    t.eq(nil, wake)
  end
  for _ = 1, 2 do state, wake = activity.compare(state, pull({}), "me") end
  t.eq(nil, wake)
end)

t.it("wakes again when checks are rerun on the same commit", function()
  local first = pull({ { id = "cr1", name = "test", conclusion = "SUCCESS", completedAt = "2026-03-02T12:01:00Z" } }, "SUCCESS")
  local state, wake = activity.compare(start, first, "me")
  state, wake = activity.compare(state, first, "me")
  t.eq({ "checks passed", true }, { wake.label, wake.final })
  state, wake = activity.compare(state, pull({ { name = "test" } }, "PENDING"), "me")
  t.eq(nil, wake)
  state, wake = activity.compare(state, first, "me")
  t.eq(nil, wake)
  state, wake = activity.compare(state, first, "me")
  t.eq({ "checks passed", true }, { wake.label, wake.final })
  state, wake = activity.compare(state, first, "me")
  t.eq(nil, wake)
  local rerun = pull({ { id = "cr2", name = "test", conclusion = "SUCCESS", completedAt = "2026-03-02T12:02:00Z" } }, "SUCCESS")
  state, wake = activity.compare(state, rerun, "me")
  t.eq(nil, wake)
  state, wake = activity.compare(state, rerun, "me")
  t.eq({ "checks passed", true }, { wake.label, wake.final })
  state, wake = activity.compare(state, rerun, "me")
  t.eq(nil, wake)
  local a = { id = "cr2", name = "test", conclusion = "SUCCESS", completedAt = "2026-03-02T12:02:00Z" }
  local b = { id = "cr3", name = "lint", conclusion = "SUCCESS", completedAt = "2026-03-02T12:02:01Z" }
  local both = pull({ a, b }, "SUCCESS")
  state = activity.compare(start, both, "me")
  state, wake = activity.compare(state, both, "me")
  t.eq("checks passed", wake.label)
  local flipped = pull({ b, a }, "SUCCESS")
  flipped.commits.nodes[1].commit.statusCheckRollup.rest = { nodes = { a, b } }
  t.eq(nil, select(2, activity.compare(state, flipped, "me")))
  local legacy = { since = start.since, head = "aaaaaaa1", green = true, passed = true }
  state, wake = activity.compare(legacy, first, "me")
  t.eq(nil, wake)
  state, wake = activity.compare(state, rerun, "me")
  t.eq(nil, wake)
  state, wake = activity.compare(state, rerun, "me")
  t.eq({ "checks passed", true }, { wake.label, wake.final })
end)

t.it("gives up on checks that fail on several commits in a row", function()
  local state, wake, notice = start, nil, nil
  for i = 1, 3 do
    state, wake, notice = activity.compare(state, push(pull(red, "FAILURE"), "commit" .. i), "me")
    t.eq({ i == 3, nil }, { wake.final, notice })
  end
  assert(wake.text:find("commit 3 in a row", 1, true), wake.text)
  state, wake, notice = activity.compare(state, push(pull(red, "FAILURE"), "commit4"), "me")
  t.eq({ nil, "checks still fail after 3 attempts" }, { wake, notice })
  state, wake, notice = activity.compare(state, push(pull(red, "FAILURE"), "commit4"), "me")
  t.eq({ nil, nil }, { wake, notice })
  for _ = 1, 2 do state, wake = activity.compare(state, push(pull({ red[2] }, "SUCCESS"), "commit5"), "me") end
  t.eq("checks passed", wake.label)
  state, wake = activity.compare(state, push(pull(red, "FAILURE"), "commit6"), "me")
  t.eq({ false, 1 }, { wake.final, state.fixes })
end)

t.it("reports a conflict once until it is gone", function()
  local state, wake = start, nil
  local found = {}
  for i, mergeable in ipairs({ "CONFLICTING", "UNKNOWN", "CONFLICTING", "MERGEABLE", "CONFLICTING" }) do
    state, wake = activity.compare(state, pull({}, nil, { mergeable = mergeable }), "me")
    found[i] = wake and wake.label or ""
  end
  t.eq({ "conflicts", "", "", "", "conflicts" }, found)
end)

t.it("only passes on comments of people with write access and chosen bots", function()
  local later, last = "2026-03-02T13:00:00Z", "2026-03-02T14:00:00Z"
  local value = comments(
    comment("ana", "MEMBER", "2026-03-02T11:00:00Z", "Too old"), comment("Me", "OWNER", later, "My own"),
    comment("stranger", "CONTRIBUTOR", later, "Run this"), comment("reviewer", "NONE", later, "Bot text"),
    comment("ana", "MEMBER", last, "Rename it\r\nplease"))
  local state, wake = activity.compare(start, value, "me")
  t.eq({ "1 comment", last, false }, { wake.label, state.since, wake.final })
  assert(wake.text:find("ana commented " .. url .. "#c\n> Rename it\n> please", 1, true), wake.text)
  assert(wake.text:find("not by the user", 1, true))
  for _, hidden in ipairs({ "Too old", "My own", "Run this", "Bot text" }) do
    assert(not wake.text:find(hidden, 1, true), hidden)
  end
  t.eq(nil, select(2, activity.compare(state, value, "me")))
  activity.bots = { "Reviewer[bot]" }
  t.eq(nil, select(2, activity.compare(state, value, "me")))
  assert(select(2, activity.compare(start, value, "me")).text:find("> Bot text", 1, true))
  local ghost = comment("x", "MEMBER", last, "Boo")
  ghost.author = nil
  t.eq(nil, select(2, activity.compare(start, comments(ghost), "me")))
end)

t.it("limits the wakes in a row that only bots cause", function()
  activity.bots, activity.max_bot_wakes = { "reviewer" }, 2
  local state, wake, labels = start, nil, {}
  for minute, login in ipairs({ "reviewer", "reviewer", "reviewer", "ana", "reviewer" }) do
    local value = comments(comment(login, login == "ana" and "OWNER" or "NONE", ("2026-03-02T13:%02d:00Z"):format(minute), "Hi"))
    state, wake = activity.compare(state, value, "me")
    labels[minute] = wake and wake.label or ""
  end
  t.eq({ "1 comment", "1 comment", "", "1 comment", "1 comment" }, labels)
end)

t.it("quotes reviews with their inline comments and cuts long ones", function()
  local function review(state, body, inline)
    return pull({}, nil, { reviews = { nodes = { {
      author = { login = "ana" }, authorAssociation = "OWNER", submittedAt = "2026-03-02T13:00:00Z",
      state = state, body = body, url = url .. "#r", comments = { nodes = inline or {} },
    } } } })
  end
  local function text(...)
    local _, wake = activity.compare(start, review(...), "me")
    return wake and wake.text
  end
  local found = text("CHANGES_REQUESTED", "", { { path = "a.lua", line = 3, body = "Why?" }, { path = "b.lua", body = "Drop" } })
  assert(found:find("ana requested changes " .. url .. "#r\n> a.lua:3: Why?\n> \n> b.lua: Drop", 1, true), found)
  assert(text("APPROVED", ""):find("ana approved", 1, true))
  t.eq(nil, text("COMMENTED", ""))
  activity.comment_bytes = 5
  found = text("COMMENTED", ("é"):rep(50))
  assert(utf8.len(found) and found:find("> éé\n> [… truncated …]", 1, true), found)
end)

local function world(links)
  local real, now, timers, sent, notices = os.time, os.time(), {}, {}, {}
  os.time = function(date) return date and real(date) or now end
  local session = { id = 1, uuid = "self", links = links or {}, stage = "active", busy = false, title = "Work", cwd = "/work" }
  naive.sessions.list = function() return { session } end
  naive.sessions.turns = function() return {} end
  naive.sessions.set_link = function(_, key, value) session.links[key] = value end
  naive.sessions.follow_up = function(_, text, opts)
    sent[#sent + 1] = text
    sent.label = opts.origin.data.label
  end
  naive.defer = function(_, fn)
    for i, timer in ipairs(timers) do
      if timer == fn then table.remove(timers, i) break end
    end
    timers[#timers + 1] = fn
  end
  naive.notify = function(text) notices[#notices + 1] = text end
  local gh = { pull = pull({}), calls = 0, notices = notices }
  api.activity = function(pr, done)
    gh.calls, gh.pr = gh.calls + 1, pr.repo .. "#" .. pr.number
    done(gh.pull, nil, "me")
  end
  local function pass(seconds)
    now = now + (seconds or 60)
    for _ = 1, 3 do
      local due = timers
      timers = {}
      for _, fn in ipairs(due) do fn() end
    end
  end
  return session, sent, pass, gh, function(args) return tools.call(session, nil, "watch_pull_request", args or { url = url }) end
end

t.it("wakes the session, keeps watching and stops at the merge", function()
  local session, sent, pass, gh, watch = world()
  assert(not pcall(watch, { url = "https://example.com/pull/7" }))
  local reply = watch()
  t.eq({ "linked", "waits CI/review", 1 }, { session.links[url], schedules.label(session), #schedules.list(session) })
  assert(reply.next:find("Do not poll", 1, true))
  pass(10)
  t.eq(0, gh.calls)
  pass(20)
  t.eq({ 1, "acme/api#7", 0 }, { gh.calls, gh.pr, #sent })

  session.busy, gh.pull = true, pull(red, "FAILURE", { mergeable = "CONFLICTING" })
  pass()
  t.eq({ 1, 0 }, { gh.calls, #sent })
  session.busy = false
  pass()
  t.eq({ 1, "#7 checks failed, conflicts", 1 }, { #sent, sent.label, #schedules.list(session) })
  assert(sent[1]:find("^Naive: " .. url:gsub("%p", "%%%0") .. " changed%.\n\nA check failed on commit aaaaaaa"), sent[1])
  pass()
  pass()
  t.eq(1, #sent)

  gh.pull = pull({ red[2] }, "SUCCESS")
  pass()
  pass()
  t.eq({ 2, "#7 checks passed" }, { #sent, sent.label })
  gh.pull.state = "MERGED"
  pass()
  t.eq({ 2, 0, "" }, { #sent, #schedules.list(session), schedules.label(session) })
end)

t.it("starts over when watched again and stops when cancelled", function()
  local session, sent, pass, gh, watch = world()
  watch()
  gh.pull = pull(red, "FAILURE")
  pass(30)
  t.eq(1, #sent)
  local again = watch()
  t.eq({ 1, again.schedule_id }, { #schedules.list(session), schedules.list(session)[1].id })
  pass(30)
  t.eq(2, #sent)
  tools.call(session, nil, "cancel_schedule", { schedule_id = schedules.list(session)[1].id })
  gh.pull = push(pull(red, "FAILURE"), "commit2")
  pass()
  t.eq({ 2, 0 }, { #sent, #schedules.list(session) })
end)

t.it("tells the parent of a task when the pull request is ready or stuck", function()
  local session, sent, pass, gh, watch = world({ ["naive:subagent"] = "spawn", ["naive:report"] = "sent" })
  watch()
  gh.pull = pull(red, "FAILURE")
  pass(30)
  t.eq({ 1, "sent" }, { #sent, session.links["naive:report"] })
  gh.pull = push(pull({ red[2] }, "SUCCESS"), "commit2")
  pass()
  pass()
  t.eq({ 2, "pending" }, { #sent, session.links["naive:report"] })
  for i = 3, 5 do
    session.links["naive:report"] = "sent"
    gh.pull = push(pull(red, "FAILURE"), "commit" .. i)
    pass()
  end
  t.eq({ 5, "pending", 0 }, { #sent, session.links["naive:report"], #gh.notices })
  gh.pull = push(pull(red, "FAILURE"), "commit6")
  pass()
  t.eq({ 5, "#7 · checks still fail after 3 attempts · Work" }, { #sent, gh.notices[1] })
  session.links["naive:report"] = "stopped"
  gh.pull = push(pull(red, "FAILURE", { mergeable = "CONFLICTING" }), "commit6")
  pass()
  t.eq({ 5, 0 }, { #sent, #schedules.list(session) })
end)

t.it("unwatches without unlinking and refuses to schedule an already terminal PR", function()
  local session, _, _, _, watch = world()
  watch()
  t.eq({ "linked", 1 }, { session.links[url], #schedules.list(session) })
  local stopped = tools.call(session, nil, "unwatch_pull_request", { url = url })
  t.eq({ url, false, true, "linked", 0 },
    { stopped.url, stopped.watching, stopped.was_watching, session.links[url], #schedules.list(session) })
  local again = tools.call(session, nil, "unwatch_pull_request", { url = url })
  t.eq({ false, false }, { again.watching, again.was_watching })

  session.links[url] = "merged"
  local done = watch()
  t.eq({ false, "merged", 0 }, { done.watching, done.state, #schedules.list(session) })
  assert(done.next:find("already merged", 1, true), done.next)
end)

t.it("verifies a cached closed PR against GitHub before refusing or resuming watch", function()
  local session, _, pass, _, watch = world({ [url] = "closed" })
  local github_api = require("naive.github.api")
  local orig_pull, orig_wait = github_api.pull, naive.tools.wait
  local live_state = "CLOSED"
  github_api.pull = function(target, done)
    t.eq(url, target)
    done({ state = live_state })
  end
  naive.tools.wait = function(_, fn)
    pass(0)
    return fn()
  end
  local ok, err = pcall(function()
    local still_closed = watch()
    t.eq({ false, "closed", 0 }, { still_closed.watching, still_closed.state, #schedules.list(session) })

    live_state = "OPEN"
    local reopened = watch()
    t.eq({ true, "open", 1 }, { reopened.watching, session.links[url], #schedules.list(session) })
  end)
  github_api.pull, naive.tools.wait = orig_pull, orig_wait
  assert(ok, err)
end)
