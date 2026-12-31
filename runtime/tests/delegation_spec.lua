local t = require("test")
local delegation = require("naive.delegation")

local function option(id, value, choices)
  local list = {}
  for i, choice in ipairs(choices) do list[i] = { id = choice, label = choice:upper(), detail = "" } end
  return { id = id, name = id, value = value, choices = list }
end

local function fixture(held, target)
  local created
  local options = { option("model", "large", { "large", "small" }) }
  if held then options[2] = option("permissions", held, { "read-only", "workspace", "full" }) end
  local parent = { id = 1, uuid = "p", provider = "codex", options = options, links = {}, status = "working", busy = true }
  local sessions = { parent }
  naive.backends.list = function() return { "codex", "claude" } end
  naive.sessions.list = t.session_list(sessions)
  naive.sessions.options = function(_, overrides)
    local list = { option("model", overrides and overrides.model or "opus", { "opus", "haiku" }) }
    if target then list[2] = option("permissions", overrides and overrides.permissions or target[1], target) end
    return list
  end
  naive.sessions.create = function(opts) created = opts end
  naive.sessions.turns = function() return {} end
  return function(args)
    created = nil
    args.agent = args.agent or "claude"
    args.task = "work"
    delegation.delegate({ session = 1, backend = "codex" }, args)
    return created
  end, sessions
end

t.it("never grants a task more than its parent has", function()
  local levels = { "read-only", "plan", "workspace", "auto", "full" }
  local run = fixture("workspace", levels)
  t.eq("workspace", run({}).options.permissions)
  t.eq("read-only", run({ options = { permissions = "read-only" } }).options.permissions)
  for _, level in ipairs({ "auto", "full", "unknown" }) do
    assert(not pcall(run, { options = { permissions = level } }), level)
  end
  t.eq("read-only", fixture("workspace", { "full", "read-only" })({}).options.permissions)
  assert(not pcall(fixture("workspace", { "full" }), {}))
  assert(not pcall(fixture("workspace"), {}))
  t.eq(nil, fixture("full")({}).options.permissions)
  local free = fixture(false, levels)
  t.eq("read-only", free({}).options.permissions)
  assert(not pcall(free, { options = { permissions = "full" } }))
end)

t.it("lists only the permissions and models an agent can pick", function()
  fixture("workspace", { "read-only", "workspace", "full" })
  local ctx = { session = 1, backend = "codex" }
  local row = delegation.agents(ctx, { agent = "claude", search = "HAI" }).agents[1]
  t.eq(1, #row.options.model.choices)
  t.eq("haiku", row.options.model.choices[1].id)
  t.eq(2, #row.options.permissions.choices)
  assert(not pcall(delegation.agents, ctx, { model = "opus" }))
  delegation.max_choices = 1
  t.eq(1, delegation.agents(ctx, { agent = "claude" }).agents[1].options.model.more)
end)

t.it("keeps an interrupted parent stopped and reports finished tasks together", function()
  local _, sessions = fixture("full", { "full" })
  local parent, sent = sessions[1], nil
  parent.busy, parent.status = false, "interrupted"
  for i = 2, 3 do
    sessions[i] = { id = i, uuid = "task-" .. i, parent = 1, provider = "claude", title = "Task " .. i,
      status = i == 2 and "done" or "error", links = { ["naive:report"] = "pending" } }
  end
  naive.sessions.turns = function(id)
    return { { error = id == 3 and "Rate limited" or nil,
      items = { { kind = "message", text = "progress" }, { kind = "message", text = ("é"):rep(40) } } } }
  end
  naive.sessions.follow_up = function(id, text) sent = { id, text } end
  naive.sessions.set_link = function(id, key, state) sessions[id].links[key] = state end
  sessions[2].background = 1
  delegation.report_bytes = 30
  delegation.deliver(1)
  assert(not sent)
  parent.status = "done"
  delegation.deliver(1)
  t.eq(1, sent[1])
  assert(sent[2]:find("2 delegated tasks", 1, true) and utf8.len(sent[2]))
  assert(sent[2]:find("task-2) completed, with background work still running:", 1, true) and sent[2]:find("task-3) failed", 1, true))
  assert(sent[2]:find("truncated", 1, true) and not sent[2]:find("progress", 1, true))
  sent = nil
  delegation.deliver(1)
  assert(not sent)
end)

t.it("delivers a message that the running turn refused, unless it was stopped", function()
  local _, sessions = fixture("full", { "full" })
  local sent, turn = nil, nil
  sessions[2] = { id = 2, uuid = "task", parent = 1, provider = "claude", root = "/work", status = "working",
    options = { option("permissions", "full", { "full" }) },
    busy = true, ready = true, steerable = true, links = { ["naive:report"] = "sent" } }
  sessions[1].root = "/work"
  naive.defer = function(_, fn) fn() end
  naive.sessions.set_link = function(id, key, state) sessions[id].links[key] = state end
  naive.sessions.steer = function(_, text)
    turn = { status = "done", items = { { kind = "prompt", status = "failed", text = text } } }
  end
  naive.sessions.turns = function() return { turn } end
  naive.sessions.follow_up = function(_, text, opts) sent = { text, opts.origin.data.agents[1].session } end
  local function send(status, item)
    sent, sessions[2].busy = nil, true
    delegation.send({ session = 1 }, { session_id = "task", message = "Also the docs" })
    sessions[2].busy, turn.status, turn.items[1].status = false, status, item
    return delegation.flush(2)
  end
  t.eq(false, send("done", "completed"))
  t.eq(true, send("done", "failed"))
  t.eq({ "Also the docs", "p" }, sent)
  t.eq(false, send("interrupted", "failed"))
  t.eq(nil, sent)
end)

t.it("sends by UUID across projects within the sender's permissions", function()
  local _, sessions = fixture("workspace", { "workspace", "full" })
  sessions[1].root = "/work"
  sessions[2] = { id = 2, uuid = "other", provider = "claude", root = "/work", ready = true, saved = true,
    options = { option("permissions", "workspace", { "workspace", "full" }) }, links = {} }
  naive.sessions.turns = function() return { {} } end
  local delivered = {}
  naive.defer = function(_, fn) fn() end
  naive.sessions.follow_up = function(id, text, opts)
    local sender = opts.origin.data.agents[1]
    delivered[#delivered + 1] = { id, sender.session, text:sub(sender.first, sender.last) }
  end
  local function send(id)
    return pcall(delegation.send, { session = 1 }, { session_id = id or "other", message = "Hi" })
  end
  assert(send())
  assert(not send("p") and not send("unknown"))
  sessions[2].options[1].value = "full"
  assert(not send())
  sessions[2].root = "/elsewhere"
  assert(not send())
  sessions[2].options[1].value = "workspace"
  assert(send())
  sessions[2].ready = false
  assert(not send())
  t.eq({ { 2, "p", "Hi" }, { 2, "p", "Hi" } }, delivered)
end)

t.it("rechecks an idle target when two messages arrive before deferred delivery", function()
  local _, sessions = fixture("full", { "full" })
  local target = { id = 2, uuid = "task", provider = "claude", root = "/elsewhere", ready = true, saved = true,
    options = { option("permissions", "full", { "full" }) }, links = {} }
  sessions[2] = target
  local deferred, sent = {}, {}
  naive.defer = function(_, fn) deferred[#deferred + 1] = fn end
  naive.sessions.turns = function() return { { status = "done" } } end
  naive.sessions.follow_up = function(_, text, opts)
    assert(not target.busy)
    target.busy = true
    local sender = opts.origin.data.agents[1]
    t.eq("p", sender.session)
    sent[#sent + 1] = text:sub(sender.first, sender.last)
  end
  for _, text in ipairs({ "First", "Second" }) do
    delegation.send({ session = 1 }, { session_id = "task", message = text })
  end
  for _, fn in ipairs(deferred) do fn() end
  t.eq({ "First" }, sent)
  target.busy = false
  assert(delegation.flush(2))
  t.eq({ "First", "Second" }, sent)
  assert(not delegation.flush(2))
end)

t.it("keeps reports pending when the parent history fails to load", function()
  local _, sessions = fixture("full", { "full" })
  sessions[1].status, sessions[1].busy = "done", false
  sessions[2] = { id = 2, parent = 1, status = "done", links = { ["naive:report"] = "pending" } }
  naive.sessions.turns = function(id) if id == 2 then return { { items = {} } } end end
  naive.sessions.load = function() end
  naive.sessions.set_link = function() error("report was not sent") end
  naive.sessions.follow_up = function() error("parent history unavailable") end
  delegation.deliver(1)
end)

t.it("carries continues and source_turn in delivered task reports", function()
  local _, sessions = fixture("full", { "full" })
  sessions[1].status, sessions[1].busy = "done", false
  sessions[2] = {
    id = 2, uuid = "child-1", title = "Audit", provider = "codex", parent = 1, cwd = "/repo", status = "done",
    links = { ["naive:report"] = "pending", ["naive:report_turn"] = "turn-parent" },
  }
  naive.sessions.turns = function(id)
    if id == 2 then
      return { { uuid = "turn-child", items = { { kind = "message", text = "All clear." } } } }
    end
    return { { uuid = "turn-parent", status = "done" } }
  end
  local links_set, sent = {}, nil
  naive.sessions.set_link = function(id, key, value)
    sessions[id].links[key] = value
    links_set[key] = value or "cleared"
  end
  naive.sessions.follow_up = function(_, _, opts) sent = opts.origin end
  delegation.deliver(1)
  t.eq("naive.results", sent.kind)
  t.eq(true, sent.continues)
  t.eq("turn-parent", sent.source_turn)
  t.eq("sent", links_set["naive:report"])
  t.eq("cleared", links_set["naive:report_turn"])
end)

t.it("respects native approval rules when delegating to an ACP agent", function()
  local levels = { "default", "full" }
  local full = fixture("full", levels)
  t.eq("full", full({}).options.permissions)
  t.eq("default", full({ options = { permissions = "default" } }).options.permissions)
  local native = fixture("default", levels)
  t.eq("default", native({}).options.permissions)
  assert(not pcall(native, { options = { permissions = "full" } }))
  assert(not pcall(fixture("workspace", levels), {}))

  local codex = fixture("default", { "read-only", "workspace", "full" })
  t.eq("read-only", codex({}).options.permissions)
  t.eq("read-only", codex({ options = { permissions = "read-only" } }).options.permissions)
  for _, broader in ipairs { "workspace", "full" } do
    assert(not pcall(codex, { options = { permissions = broader } }), broader)
  end

  local claude = fixture("default", { "read-only", "default", "workspace", "plan", "auto", "full" })
  t.eq("default", claude({}).options.permissions)
  t.eq("read-only", claude({ options = { permissions = "read-only" } }).options.permissions)
  t.eq("plan", claude({ options = { permissions = "plan" } }).options.permissions)
  for _, broader in ipairs { "workspace", "auto", "full" } do
    assert(not pcall(claude, { options = { permissions = broader } }), broader)
  end
  local listed = delegation.agents({ session = 1, backend = "claude" }, { agent = "claude" }).agents[1]
  local ids = {}
  for _, choice in ipairs(listed.options.permissions.choices) do
    ids[#ids + 1] = choice.id
  end
  t.eq({ "read-only", "default", "plan" }, ids)
end)

t.it("interrupts another running session within permissions and points delegates to stop_task", function()
  local _, sessions = fixture("workspace", { "workspace", "full" })
  sessions[2] = { id = 2, uuid = "peer", provider = "claude", root = "/work", ready = true, busy = true,
    status = "working", options = { option("permissions", "workspace", { "workspace", "full" }) }, links = {} }
  sessions[3] = { id = 3, uuid = "child", parent = 1, provider = "claude", root = "/work", ready = true, busy = true,
    status = "working", options = { option("permissions", "workspace", { "workspace", "full" }) },
    links = { ["naive:report"] = "pending" } }
  local interrupted = {}
  naive.defer = function(_, fn) fn() end
  naive.sessions.interrupt = function(id) interrupted[#interrupted + 1] = id return true end

  assert(not pcall(delegation.interrupt, { session = 1 }, { session_id = "p" }))
  assert(not pcall(delegation.interrupt, { session = 1 }, { session_id = "child" }))
  sessions[2].options[1].value = "full"
  assert(not pcall(delegation.interrupt, { session = 1 }, { session_id = "peer" }))
  sessions[2].options[1].value = "workspace"
  local active = delegation.interrupt({ session = 1 }, { session_id = "peer" })
  t.eq({ "peer", "interrupting", true, 2 }, { active.session_id, active.status, active.interrupted, interrupted[1] })
  sessions[2].busy, sessions[2].status = false, "done"
  local idle = delegation.interrupt({ session = 1 }, { session_id = "peer" })
  t.eq({ false, "done", 1 }, { idle.interrupted, idle.status, #interrupted })
end)

t.it("settles the calling session at turn end and settles idle peer sessions within permissions", function()
  local _, sessions = fixture("workspace", { "workspace", "full" })
  sessions[2] = { id = 2, uuid = "peer", provider = "claude", root = "/work", ready = true, busy = false,
    status = "done", options = { option("permissions", "workspace", { "workspace", "full" }) }, links = {} }
  local stages = {}
  naive.system = function() end
  naive.defer = function(_, fn) fn() end
  naive.sessions.set_stage = function(id, stage)
    sessions[id].stage = stage
    stages[#stages + 1] = { id, stage }
  end

  local self_reply = delegation.settle({ session = 1 }, {})
  t.eq({ true, true, nil }, { self_reply.settled, self_reply.settles_when_turn_ends, sessions[1].stage })
  sessions[1].busy = false
  naive.sessions.events.finished:emit({ session = sessions[1], turn_uuid = "t1", outcome = "interrupted" })
  t.eq(nil, sessions[1].stage)

  delegation.settle({ session = 1 }, {})
  naive.sessions.events.synced:emit({ session = sessions[1] })
  t.eq(nil, sessions[1].stage)
  naive.sessions.events.finished:emit({ session = sessions[1], turn_uuid = "t2", outcome = "completed" })
  t.eq("settled", sessions[1].stage)

  local reopen = delegation.settle({ session = 1 }, { settled = false })
  t.eq({ false, nil }, { reopen.settled, sessions[1].stage })

  sessions[2].busy = true
  assert(not pcall(delegation.settle, { session = 1 }, { session_id = "peer" }))
  sessions[2].busy = false
  sessions[2].options[1].value = "full"
  assert(not pcall(delegation.settle, { session = 1 }, { session_id = "peer" }))
  sessions[2].options[1].value = "workspace"
  local peer = delegation.settle({ session = 1 }, { session_id = "peer" })
  t.eq({ "peer", true, "settled" }, { peer.session_id, peer.settled, sessions[2].stage })
  local peer_reopen = delegation.settle({ session = 1 }, { session_id = "peer", settled = false })
  t.eq({ false, nil }, { peer_reopen.settled, sessions[2].stage })
end)
