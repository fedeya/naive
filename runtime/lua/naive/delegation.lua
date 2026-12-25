-- Let an agent hand tasks to other agents and models. Each task is a child
-- session. Links record what the parent still has to hear, so a report
-- survives a restart.
local M = {
  max_depth = 1, -- Delegated tasks cannot delegate again by default.
  max_running = 6, -- Per parent.
  report_bytes = 24000, -- Shared by the results in one message.
  max_choices = 30, -- Per option in list_agents.
}

local subagent, report = "naive:subagent", "naive:report"

-- How much each bundled permission allows. A task never gets more than its
-- parent. An unranked level only matches itself.
M.levels = { plan = 1, ["read-only"] = 1, workspace = 2, auto = 3, full = 4 }

local function find(sessions, key, value)
  for _, session in ipairs(sessions) do
    if session[key] == value then return session end
  end
end

local function by_id(list, id)
  return find(list or {}, "id", id)
end

-- A task run by the same agent starts from its parent's choices.
local function catalog(session, agent, overrides)
  local options = naive.sessions.options(agent, overrides, agent == session.provider and session.id or nil)
  if #options == 0 then
    -- The worker starts on demand and publishes its options later.
    naive.defer(0, function() naive.sessions.connect(agent) end)
  end
  return options
end

---Whether a task may use a level, given the most its parent can grant.
local function allows(ceiling, level)
  local most, wanted = M.levels[ceiling], M.levels[level]
  return level == ceiling or most ~= nil and wanted ~= nil and wanted <= most
end

---The most that the caller can grant to a task run by another agent. Without
---permissions of its own, that is what the user chose for new sessions.
local function ceiling(session, agent)
  assert(#session.options > 0, "This session's options are still loading. Try again shortly.")
  local held = by_id(session.options, "permissions")
  -- Never read this from options that include the caller's request.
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
  local session = assert(by_id(naive.sessions.list(), ctx.session), "Unknown session")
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

---Count the delegated sessions above and including this one.
local function depth(sessions, session)
  local count = 0
  while session do
    if session.links[report] then count = count + 1 end
    session = session.parent and by_id(sessions, session.parent)
  end
  return count
end

---@param ctx Naive.AgentContext
---@param args {task: string, agent?: string, model?: string, options?: table<string,string>, title?: string}
function M.delegate(ctx, args)
  local agent = args.agent or ctx.backend
  known(agent)
  local sessions = naive.sessions.list()
  local session = assert(by_id(sessions, ctx.session), "Unknown session")
  assert(depth(sessions, session) < M.max_depth, "This task was delegated and cannot delegate further")
  local running = 0
  for _, child in ipairs(sessions) do
    if child.parent == session.id and child.links[report] and child.busy then running = running + 1 end
  end
  assert(running < M.max_running, "Already running " .. running .. " tasks. End your turn and wait for a result.")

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

  return naive.sessions.create({
    parent = session.id, backend = agent, background = true, prompt = args.task,
    title = args.title and naive.str.truncate((args.title:gsub("%s+", " ")), 64),
    options = chosen, links = { [subagent] = "spawn", [report] = "pending" },
  }, function(child, reason)
    assert(child, reason)
    local model = by_id(child.options, "model")
    return {
      session_id = child.uuid, agent = agent, model = model and model.value,
      permissions = chosen.permissions, cwd = child.cwd,
      next = "Naive will send you the result in a new message. Do not poll.",
    }
  end)
end

---A task that this session delegated.
local function task(ctx, uuid)
  local child = find(naive.sessions.list({ writable = true }), "uuid", uuid)
  assert(child and child.parent == ctx.session and child.links[report], "Unknown task in this session")
  return child
end

---@param ctx Naive.AgentContext
---@param args {session_id: string, message: string}
function M.continue(ctx, args)
  local child = task(ctx, args.session_id)
  local function send()
    local turns = naive.sessions.turns(child.id, { last = 1, items = 0 })
    assert(turns and turns[1], "Could not load this task's conversation")
    naive.defer(0, function()
      naive.sessions.set_link(child.id, report, "pending")
      naive.sessions.follow_up(child.id, args.message)
    end, true)
    return { session_id = child.uuid, next = "Naive will send you the result in a new message. Do not poll." }
  end
  assert(not child.busy, "This task is still running. Wait for its result or call stop_task first.")
  if naive.sessions.turns(child.id, { last = 1, items = 0 }) then return send() end
  return naive.sessions.load(child.id, send)
end

---@param ctx Naive.AgentContext
---@param args {session_id: string}
function M.stop(ctx, args)
  local child = task(ctx, args.session_id)
  if not child.busy then return { session_id = child.uuid, status = child.status } end
  naive.defer(0, function()
    -- The parent asked for this, so it needs no report.
    if naive.sessions.interrupt(child.id) then
      naive.sessions.set_link(child.id, report, "stopped")
    else
      naive.notify("Could not stop the delegated task")
    end
  end, true)
  return { session_id = child.uuid, status = "stopping" }
end

local outcomes = { done = "completed", interrupted = "interrupted", error = "failed" }

-- The last message of the last turn is the answer. The rest is progress.
local function result(child, budget)
  if not naive.sessions.turns(child.id, { last = 1, items = 0 }) then naive.sessions.load(child.id) end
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

local delivering = {}

---Send the finished tasks to an idle parent. A parent that is busy hears about
---them after its turn. One that was interrupted or failed stays stopped until
---the user continues it.
---@param id Naive.SessionId
function M.deliver(id)
  if delivering[id] then return end
  local function ready()
    local parent = by_id(naive.sessions.list({ writable = true }), id)
    return parent and parent.status == "done" and not parent.busy
  end
  local function finished()
    local children = {}
    for _, child in ipairs(naive.sessions.list({ writable = true })) do
      if child.parent == id and child.links[report] == "pending" and not child.busy and outcomes[child.status] then
        children[#children + 1] = child
      end
    end
    return children
  end
  local children = ready() and finished() or {}
  if #children == 0 then return end

  delivering[id] = true
  local guard <close> = setmetatable({}, { __close = function() delivering[id] = nil end })
  local parts = { "Naive: " .. (#children == 1 and "a delegated task has" or #children .. " delegated tasks have")
    .. " finished. The quoted text was written by the agents, not by the user." }
  for _, child in ipairs(children) do
    parts[#parts + 1] = ("%s (%s, session_id %s) %s:\n> %s"):format(
      child.title or "Task", child.provider, child.uuid, outcomes[child.status],
      (result(child, M.report_bytes // #children):gsub("\n", "\n> ")))
  end
  if not naive.sessions.turns(id, { last = 1, items = 0 }) then naive.sessions.load(id) end
  -- Loading takes time. The user may have continued either side meanwhile.
  if not ready() then return end
  local fresh = finished()
  for _, child in ipairs(children) do
    if not by_id(fresh, child.id) then return naive.defer(0, function() M.deliver(id) end, true) end
  end
  -- Links apply before the prompt leaves. A report sent twice could wake the
  -- parent forever, so one that the provider refuses is left to read_session.
  for _, child in ipairs(children) do naive.sessions.set_link(child.id, report, "sent") end
  naive.sessions.follow_up(id, table.concat(parts, "\n\n"))
end

naive.group("delegation", { clear = true }):on("session.finish", function(event)
  local session = by_id(naive.sessions.list(), event.session.id)
  if not session then return end
  if session.parent and session.links[report] == "pending" then M.deliver(session.parent) end
  naive.defer(0, function() M.deliver(session.id) end, true)
end, { desc = "Report delegated tasks" })

return M
