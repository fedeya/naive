local checkouts = require("naive.checkouts")
local lineage = require("naive.lineage")
local reports = require("naive.reports")
local moves = require("naive.moves")
local turns = require("naive.turns")

local M = {
  wait_seconds = 20,
  report_bytes = 24000,
  max_choices = 30,
}

local subagent, report, report_turn, isolation = "naive:subagent", "naive:report", "naive:report_turn", "naive:isolation"

---Where an isolated session works, starting at the commit its creator has.
---@param base string
---@return Naive.CheckoutSource
function M.checkout(base) return checkouts.git({ base = base }) end

M.levels = { plan = 1, ["read-only"] = 1, workspace = 2, auto = 3, full = 4 }

local function find(sessions, key, value)
  for _, session in ipairs(sessions) do
    if session[key] == value then return session end
  end
end

local function by_id(list, id)
  return find(list or {}, "id", id)
end

local function catalog(session, agent, overrides)
  local options = naive.sessions.options(agent, overrides, agent == session.provider and session.id or nil)
  if #options == 0 then
    naive.defer(0, function() naive.sessions.connect(agent) end)
  end
  return options
end

---Whether a task may use a level, given the most its parent can grant.
local function allows(ceiling, level)
  local most, wanted = M.levels[ceiling], M.levels[level]
  return level == ceiling
    or ceiling == "full" and level == "default"
    or ceiling == "default" and wanted ~= nil and wanted <= 1
    or most ~= nil and wanted ~= nil and wanted <= most
end

---The most that the caller can grant to a task run by another agent. Without
---permissions of its own, that is what the user chose for new sessions.
local function ceiling(session, agent)
  assert(#session.options > 0, "This session's options are still loading. Try again shortly.")
  local held = by_id(session.options, "permissions")
  local target = by_id(naive.sessions.options(agent), "permissions")
  return held and held.value or target and target.value, held ~= nil
end

---@param session Naive.Session
---@param agent string
---@param options Naive.SessionOption[]
---@param wanted? string
---@return string?
local function permissions(session, agent, options, wanted)
  local target = by_id(options, "permissions")
  local most, held = ceiling(session, agent)
  if not target then
    assert(not wanted, agent .. " has no permissions option")
    assert(not held or allows(most, "full"),
      agent .. " cannot enforce this session's permissions (" .. tostring(most) .. ")")
    return
  end
  if wanted then
    assert(by_id(target.choices, wanted), "Unknown permissions for " .. agent .. ": " .. wanted)
    assert(allows(most, wanted), "A task cannot have broader permissions than this session (" .. most .. ")")
    return wanted
  end
  if by_id(target.choices, most) then return most end
  local best
  for _, choice in ipairs(target.choices) do
    if allows(most, choice.id) and (not best or M.levels[choice.id] > M.levels[best]) then best = choice.id end
  end
  return assert(best, agent .. " has no permissions within this session's (" .. most .. ")")
end

local function known(agent)
  for _, name in ipairs(naive.backends.list()) do
    if name == agent then return end
  end
  error("Unknown agent: " .. agent .. ". Call list_agents.")
end

---@param ctx Naive.AgentContext
---@param args {agent?: string, model?: string, search?: string}
function M.agents(ctx, args)
  assert(not args.model or args.agent, "Pass the agent that offers this model")
  if args.agent then known(args.agent) end
  local session = assert(naive.sessions.list({ id = ctx.session })[1], "Unknown session")
  local search = args.search and naive.str.lower(args.search)
  local rows = naive.json.decode("[]")
  for _, agent in ipairs(args.agent and { args.agent } or naive.backends.list()) do
    local options = catalog(session, agent, args.model and { model = args.model })
    local row = { agent = agent, current = agent == ctx.backend, loading = #options == 0 or nil }
    if args.model and #options > 0 then
      local model = by_id(options, "model")
      assert(model and model.value == args.model, "Unknown model for " .. agent .. ": " .. args.model)
    end
    for _, option in ipairs(options) do
      local most = option.id == "permissions" and ceiling(session, agent)
      local choices, more = naive.json.decode("[]"), 0
      for _, choice in ipairs(option.choices) do
        local text = naive.str.lower(choice.id .. " " .. choice.label)
        local matches = option.id ~= "model" or not search or text:find(search, 1, true)
        if matches and (not most or allows(most, choice.id)) then
          if #choices < M.max_choices then
            choices[#choices + 1] = {
              id = choice.id, label = choice.label,
              detail = choice.detail ~= "" and choice.detail or nil,
            }
          else
            more = more + 1
          end
        end
      end
      row.options = row.options or {}
      row.options[option.id] = {
        default = not most and option.value or nil, choices = choices, more = more > 0 and more or nil,
      }
    end
    rows[#rows + 1] = row
  end
  return { agents = rows }
end

---@param id Naive.SessionId
---@return string? uuid
local function latest(id)
  local turns = naive.sessions.turns(id, { last = 1, items = 0 })
  return turns and turns[1] and turns[1].uuid
end

---@param ctx Naive.AgentContext
---@param args {agent?: string, model?: string, options?: table<string,string>, title?: string, isolation?: string}
---@param prompt string
---@param reports boolean Whether the session is a task of the caller.
local function start(ctx, args, prompt, reports)
  local agent = args.agent or ctx.backend
  known(agent)
  assert(not args.isolation or args.isolation == "worktree" or args.isolation == "none",
    "Expected worktree or none for isolation")
  local session = assert(naive.sessions.list({ id = ctx.session })[1], "Unknown session")

  local chosen = {}
  for id, value in pairs(args.options or {}) do
    assert(type(value) == "string", "Expected a choice ID for " .. id)
    chosen[id] = value
  end
  assert(not (args.model and chosen.model), "Choose the model once")
  chosen.model = args.model or chosen.model
  local options = catalog(session, agent, chosen)
  assert(#options > 0, "The options for " .. agent .. " are still loading. Call list_agents and try again.")
  for id, value in pairs(chosen) do
    local option = by_id(options, id)
    assert(option and option.value == value,
      "Unknown " .. id .. " for " .. agent .. ": " .. value .. ". Call list_agents.")
  end
  chosen.permissions = permissions(session, agent, options, chosen.permissions)

  local isolated = args.isolation == "worktree"
  return naive.sessions.create({
    parent = session.id, backend = agent, background = true, prompt = prompt,
    title = args.title and naive.str.truncate((args.title:gsub("%s+", " ")), 64),
    options = chosen, prepare = isolated, detached = not reports,
    links = lineage.links(session.id, reports and "delegated" or "spawned", {
      [isolation] = isolated and session.cwd or nil,
      [subagent] = reports and "spawn" or nil, [report] = reports and "pending" or nil,
      [report_turn] = reports and latest(session.id) or nil,
    }),
  }, function(child, reason)
    assert(child, reason)
    local model = by_id(child.options, "model")
    return {
      session_id = child.uuid, agent = agent, model = model and model.value,
      permissions = chosen.permissions, isolation = isolated and "worktree" or "none",
      cwd = not isolated and child.cwd or nil,
      next = reports and "Continue other work or end your turn. Naive will send you the result in a new message. Do not poll." or nil,
    }
  end)
end

---@param ctx Naive.AgentContext
---@param args {task: string, agent?: string, model?: string, options?: table<string,string>, title?: string, isolation?: string}
function M.delegate(ctx, args) return start(ctx, args, args.task, true) end

---@param ctx Naive.AgentContext
---@param args {prompt: string, agent?: string, model?: string, options?: table<string,string>, title?: string, isolation?: string}
function M.create(ctx, args) return start(ctx, args, args.prompt, false) end

local failures = {}
local group = naive.scope("delegation", { clear = true, role = "daemon" })

group:hook(naive.sessions.before_prepare, function(event)
  local from, id = event.session.links[isolation], event.session.id
  if not from then return end
  event.source = function(path, done, step)
    local function finish(checkout, reason)
      if checkout and checkout.cwd == path then
        checkout, reason = nil, "A worktree needs a Git repository with a commit"
      end
      failures[id] = not checkout and (reason or "unknown error") or nil
      done(checkout, reason)
      if not checkout and event.session.parent then
        naive.defer(0, function() M.deliver(event.session.parent) end, true)
      end
    end
    local head = naive.system({ "git", "rev-parse", "--verify", "HEAD" }, { cwd = from, timeout = 10000 })
    local base = head.code == 0 and head.stdout:match("^%x+")
    if not base then return finish(nil, "A worktree needs a Git repository with a commit") end
    M.checkout(base)(path, finish, step, event.session)
  end
end, { desc = "Give delegated sessions their own worktree" })

---A task that this session delegated.
local function task(ctx, uuid)
  local child = uuid and naive.sessions.list({ uuid = uuid, writable = true })[1]
  assert(child and child.parent == ctx.session and child.links[report], "Unknown task in this session")
  return child
end

local waiting, added, pending_settle = {}, {}, {}

---@param list table<Naive.SessionId, Naive.AgentPrompt[]>
---@param id Naive.SessionId
---@param prompt Naive.AgentPrompt
local function post(list, id, prompt)
  list[id] = list[id] or {}
  table.insert(list[id], prompt)
end

---A message must not reach more than the sender could do by itself.
local function reaches(session, target)
  local own = by_id(target.options, "permissions")
  if #target.options == 0 then
    catalog(target, target.provider)
    error("The target's options are still loading. Try again shortly.")
  end
  local most, held = ceiling(session, target.provider)
  assert(not own and not held or allows(most, own and own.value or "full"),
    "The target has broader permissions than this session")
end

---@param ctx Naive.AgentContext
---@param args {session_id: string, message: string}
function M.send(ctx, args)
  local session = assert(naive.sessions.list({ id = ctx.session, writable = true })[1], "Unknown session")
  local target = assert(args.session_id and naive.sessions.list({ uuid = args.session_id, writable = true })[1], "Unknown session")
  assert(target.id ~= session.id, "Choose another session")
  assert(target.ready and (target.saved or target.busy), "That session has not started yet")
  reaches(session, target)

  local id = target.id
  local own = target.parent == session.id and target.links[report] ~= nil
  local sender_turn = latest(session.id)
  local prompt = reports.message(session, args.message, own, sender_turn)
  local reply = {
    session_id = target.uuid,
    next = own and "Naive will send you the result in a new message. Do not poll." or nil,
  }
  local function deliver()
    local now = naive.sessions.list({ id = id, writable = true })[1]
    if not now then return end
    reaches(session, now)
    if own then
      naive.sessions.set_link(id, report, "pending")
      naive.sessions.set_link(id, report_turn, sender_turn)
    end
    if now.steerable then
      post(added, id, prompt)
      return naive.sessions.steer(id, prompt.text, { origin = prompt.origin })
    end
    if now.busy or target.busy then
      post(waiting, id, prompt)
      if not now.busy then M.flush(id) end
      return
    end
    naive.sessions.follow_up(id, prompt.text, { origin = prompt.origin })
  end

  local function send()
    if target.busy then
      reply.status = target.steerable and "added to the running turn" or "queued until its turn ends"
    else
      local turns = naive.sessions.turns(id, { last = 1, items = 0 })
      assert(turns and turns[1], "Could not load that conversation")
      reply.status = "sent"
    end
    naive.defer(0, deliver, true)
    return reply
  end
  if target.busy or naive.sessions.turns(id, { last = 1, items = 0 }) then return send() end
  return naive.sessions.load(id, send)
end

---Send what a finished turn could not take. Returns whether a turn starts.
---@param id Naive.SessionId
---@return boolean
function M.flush(id)
  local prompts, turns = {}, naive.sessions.turns(id, { last = 1 })
  local turn = turns and turns[1]
  local missed = {}
  for _, item in ipairs(turn and turn.items or {}) do
    if item.kind == "prompt" and item.status ~= "completed" and item.text then missed[item.text] = true end
  end
  for _, prompt in ipairs(added[id] or {}) do
    if missed[prompt.text] then prompts[#prompts + 1] = prompt end
  end
  table.move(waiting[id] or {}, 1, #(waiting[id] or {}), #prompts + 1, prompts)
  added[id], waiting[id] = nil, nil
  if turn and turn.status == "done" and moves.pending(id) then
    if #prompts > 0 then waiting[id] = prompts end
    return true
  end
  if #prompts == 0 then return false end
  local session = naive.sessions.list({ id = id, writable = true })[1]
  if not session or session.busy then return false end
  if not turn or turn.status ~= "done" then
    naive.notify("Discarded a message for a stopped session")
    return false
  end
  local prompt = reports.join(prompts)
  naive.sessions.follow_up(id, prompt.text, { origin = prompt.origin })
  return true
end

---Tasks of a session that it still has to hear about.
local function pending(sessions, id)
  local tasks = {}
  for _, child in ipairs(sessions) do
    if child.parent == id and child.links[report] == "pending" then tasks[#tasks + 1] = child end
  end
  return tasks
end

---@param ctx Naive.AgentContext
---@param args {session_id: string}
function M.stop(ctx, args)
  local child = task(ctx, args.session_id)
  local sessions = naive.sessions.list({ writable = true })
  if not child.busy and #pending(sessions, child.id) == 0 then
    return { session_id = child.uuid, status = child.status }
  end
  local tasks = { child }
  for _, stopping in ipairs(tasks) do
    assert(stopping.ready or not stopping.busy, "A task is still preparing its worktree. Try again shortly.")
    table.move(pending(sessions, stopping.id), 1, #sessions, #tasks + 1, tasks)
  end
  for _, stopping in ipairs(tasks) do
    naive.defer(0, function()
      local now = naive.sessions.list({ id = stopping.id, writable = true })[1]
      if not now then return end
      if now.busy and not naive.sessions.interrupt(now.id) then
        return naive.notify("Could not stop the delegated task")
      end
      waiting[now.id], added[now.id] = nil, nil
      naive.sessions.set_link(now.id, report, "stopped")
      naive.sessions.set_link(now.id, report_turn)
    end, true)
  end
  return { session_id = child.uuid, status = "stopping" }
end

---@param ctx Naive.AgentContext
---@param args {session_id: string}
function M.interrupt(ctx, args)
  local session = assert(naive.sessions.list({ id = ctx.session, writable = true })[1], "Unknown session")
  local target = assert(args.session_id and naive.sessions.list({ uuid = args.session_id, writable = true })[1], "Unknown session")
  assert(target.id ~= session.id, "Choose another session")
  assert(not (target.parent == session.id and target.links[report]), "Use stop_task to stop a delegated task")
  reaches(session, target)
  if not target.busy then
    return { session_id = target.uuid, status = target.status, interrupted = false }
  end
  assert(target.ready, "That session is still preparing its worktree. Try again shortly.")
  local id = target.id
  naive.defer(0, function()
    local now = naive.sessions.list({ id = id, writable = true })[1]
    if not now or not now.busy then return end
    if not naive.sessions.interrupt(now.id) then
      naive.notify("Could not interrupt " .. (now.title or "session"))
    end
  end, true)
  return { session_id = target.uuid, status = "interrupting", interrupted = true }
end

---@param ctx Naive.AgentContext
---@param args {session_id?: string, settled?: boolean}
function M.settle(ctx, args)
  local session = assert(naive.sessions.list({ id = ctx.session, writable = true })[1], "Unknown session")
  local settled = args.settled ~= false
  local target = session
  if args.session_id and args.session_id ~= session.uuid then
    target = assert(naive.sessions.list({ uuid = args.session_id, writable = true })[1], "Unknown session")
    reaches(session, target)
    if settled then
      assert(not target.busy and target.status ~= "needs_input" and not moves.pending(target.id),
        "Wait for or interrupt that session before settling it")
    end
    local id = target.id
    naive.defer(0, function()
      local now = naive.sessions.list({ id = id, writable = true })[1]
      if not now then return end
      reaches(session, now)
      if settled and (now.busy or now.status == "needs_input" or moves.pending(now.id)) then return end
      naive.sessions.set_stage(id, settled and "settled" or nil)
    end, true)
    return { session_id = target.uuid, settled = settled, stage = settled and "settled" or nil }
  end
  if not settled then
    pending_settle[session.id] = nil
    if session.stage == "settled" then
      local id = session.id
      naive.defer(0, function()
        if naive.sessions.list({ id = id, writable = true })[1] then naive.sessions.set_stage(id) end
      end, true)
    end
    return { session_id = session.uuid, settled = false }
  end
  pending_settle[session.id] = true
  return {
    session_id = session.uuid, settled = true, settles_when_turn_ends = true,
    next = "This session will settle when your turn finishes.",
  }
end

local outcomes = { done = "completed", interrupted = "interrupted", error = "failed" }

local function answer(child, budget)
  if failures[child.id] then return "Could not create the worktree: " .. failures[child.id] end
  local turns = naive.sessions.turns(child.id, { last = 1 })
  local turn = turns and turns[1]
  local text
  for _, item in ipairs(turn and turn.items or {}) do
    if item.kind == "message" and item.text and item.text:find("%S") then text = item.text end
  end
  if turn and turn.error then text = "Error: " .. turn.error .. (text and "\n\n" .. text or "") end
  text = text or "No reply."
  if #text > budget then
    text = text:sub(1, utf8.offset(text, 0, budget + 1) - 1) .. "\n[… truncated, use read_session …]"
  end
  return text
end

---Tasks of a session that ended without being reported. One that waits for its
---own tasks has not ended, because their results start another turn in it.
local function finished(id)
  local children, sessions = {}, naive.sessions.list({ writable = true })
  for _, child in ipairs(pending(sessions, id)) do
    if not child.busy and not waiting[child.id] and not moves.pending(child.id) and outcomes[child.status]
      and (child.status ~= "done" or #pending(sessions, child.id) == 0) then
      children[#children + 1] = child
    end
  end
  return children
end

---@param from? string Turn UUID.
---@param to? string Turn UUID.
---@param kind string
local function relate(from, to, kind)
  if from and to then naive.sessions.relate_turns({ from = from, to = to, kind = kind }, function() end) end
end

---@param ctx Naive.AgentContext
---@param args {session_ids?: string[], seconds?: integer}
function M.wait(ctx, args)
  local seconds = args.seconds or M.wait_seconds
  assert(math.type(seconds) == "integer" and seconds >= 0 and seconds <= 45, "Expected 0 to 45 seconds")
  local wanted
  for _, uuid in ipairs(args.session_ids or {}) do
    wanted = wanted or {}
    wanted[task(ctx, uuid).uuid] = true
  end
  local loaded, deadline = {}, os.time() + seconds
  local function check()
    local done, running = {}, naive.json.decode("[]")
    for _, child in ipairs(finished(ctx.session)) do
      if not wanted or wanted[child.uuid] then
        done[#done + 1] = child
        if not failures[child.id] and not loaded[child.id]
          and not naive.sessions.turns(child.id, { last = 1, items = 0 }) then
          loaded[child.id] = true
          return naive.sessions.load(child.id, check)
        end
      end
    end
    for _, child in ipairs(pending(naive.sessions.list(), ctx.session)) do
      if (not wanted or wanted[child.uuid]) and not by_id(done, child.id) then
        running[#running + 1] = { session_id = child.uuid, title = child.title, status = child.status }
      end
    end
    if #done == 0 and #running > 0 and os.time() < deadline then return naive.tools.wait(500, check) end
    local rows, ended = naive.json.decode("[]"), {}
    for i, child in ipairs(done) do
      ended[i] = latest(child.id)
      rows[#rows + 1] = {
        session_id = child.uuid, title = child.title, status = outcomes[child.status], cwd = child.cwd,
        background = (child.background or 0) > 0 and child.background or nil,
        result = answer(child, M.report_bytes // #done),
      }
    end
    if #done > 0 then
      local caller = latest(ctx.session)
      naive.defer(0, function()
        for i, child in ipairs(done) do
          naive.sessions.set_link(child.id, report, "sent")
          naive.sessions.set_link(child.id, report_turn)
          relate(ended[i], caller, "reported")
        end
      end, true)
    end
    return {
      finished = rows, running = running,
      next = #rows == 0 and #running > 0
        and "Still running. Continue other work or end your turn. Naive will send you each result." or nil,
    }
  end
  return check()
end

local delivering = {}

---Send the finished tasks to an idle parent. A parent that is busy hears about
---them after its turn. One that was interrupted or failed stays stopped until
---the user continues it.
---@param id Naive.SessionId
function M.deliver(id)
  if delivering[id] then return end
  local function ready()
    local parent = naive.sessions.list({ id = id, writable = true })[1]
    return parent and parent.status == "done" and not parent.busy and not moves.pending(id) and parent
  end
  local parent = ready()
  local children = parent and finished(id) or {}
  if #children == 0 then return end

  delivering[id] = true
  local guard <close> = setmetatable({}, { __close = function() delivering[id] = nil end })
  local tasks = {}
  for _, child in ipairs(children) do
    if not failures[child.id] and not naive.sessions.turns(child.id, { last = 1, items = 0 }) then
      naive.sessions.load(child.id)
    end
    tasks[#tasks + 1] = {
      title = child.title or "Task", agent = child.provider, session = child.uuid, turn = latest(child.id),
      source_turn = child.links[report_turn],
      status = outcomes[child.status], cwd = child.cwd ~= parent.cwd and child.cwd or nil,
      background = (child.background or 0) > 0, text = answer(child, M.report_bytes // #children),
    }
  end
  if not naive.sessions.turns(id, { last = 1, items = 0 }) then naive.sessions.load(id) end
  if not ready() or not naive.sessions.turns(id, { last = 0 }) then return end
  local fresh = finished(id)
  for _, child in ipairs(children) do
    if not by_id(fresh, child.id) then return naive.defer(0, function() M.deliver(id) end, true) end
  end
  for _, child in ipairs(children) do
    naive.sessions.set_link(child.id, report, "sent")
    naive.sessions.set_link(child.id, report_turn)
  end
  local prompt = reports.results(tasks)
  naive.sessions.follow_up(id, prompt.text, { origin = prompt.origin })
end

local function deliver_pending(id, outcome)
  local wants_settle
  if outcome ~= nil then
    wants_settle = pending_settle[id]
    pending_settle[id] = nil
  end
  if M.flush(id) then return end
  local session = naive.sessions.list({ id = id })[1]
  if not session then return end
  if session.parent and session.links[report] == "pending" then M.deliver(session.parent) end
  if wants_settle and outcome == "completed" and not session.busy and not moves.pending(id)
    and #finished(id) == 0 and naive.sessions.list({ id = id, writable = true })[1] then
    naive.sessions.set_stage(id, "settled")
  end
  naive.defer(0, function() M.deliver(id) end, true)
end

local kinds = { ["naive.results"] = "reported", ["naive.messages"] = "messaged" }

---Relate a turn to the ones that wrote a prompt or an added message.
---@param turn Naive.Turn
---@param item Naive.TranscriptItem
local function relate_authors(turn, item)
  local origin = item.status == "completed" and type(item.data) == "table" and item.data.origin
  local kind = origin and kinds[origin.kind]
  for _, agent in ipairs(kind and origin.data.agents or {}) do relate(agent.turn, turn.uuid, kind) end
end

group:on(naive.sessions.events.started, function(event)
  local turn = turns.find(event.session.id, event.turn_uuid, { items = 0 })
  if turn then relate_authors(turn, turn.prompt_item) end
end, { desc = "Relate turns to the agents that prompted them" })

group:on(naive.sessions.events.finished, function(event)
  local id = event.session.id
  local turn = turns.find(id, event.turn_uuid)
  for _, item in ipairs(turn and turn.items or {}) do
    if item.kind == "prompt" then relate_authors(turn, item) end
  end
  deliver_pending(id, event.outcome)
end, { desc = "Deliver messages and task results" })

group:on(naive.sessions.events.synced, function(event)
  local id = event.session.id
  if waiting[id] and not naive.sessions.turns(id, { last = 0 }) then
    return naive.sessions.load(id, function() deliver_pending(id) end)
  end
  deliver_pending(id, event.outcome)
end, { desc = "Resume delivery after history sync" })

return M
