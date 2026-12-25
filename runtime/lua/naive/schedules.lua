-- Send a prompt to a session later, repeatedly or once something that it
-- waits for happens. Each schedule is a link of its session, so it survives a
-- restart and goes away with the session.
local ui = require("naive.ui")
local M = {
  poll_seconds = 60, -- Between checks of the pull requests that sessions wait for.
}
local prefix = "naive:schedule:"
local pull = "^https://github%.com/[%w_.-]+/[%w_.-]+/pull/(%d+)$"

-- A schedule that waits has no time until what it waits for happens.
local function decode(session, key)
  if key:sub(1, #prefix) ~= prefix then return end
  local ok, item = pcall(naive.json.decode, session.links[key])
  if ok and type(item) == "table" and type(item.prompt) == "string"
    and (type(item.next) == "number" or type(item.pr) == "string" or type(item.session) == "string") then
    item.id = key:sub(#prefix + 1)
    return item
  end
end

---In the order they run. Those that still wait come last.
---@param session Naive.Session
function M.list(session)
  local items = {}
  for key in pairs(session.links) do items[#items + 1] = decode(session, key) end
  table.sort(items, function(a, b)
    if a.next ~= b.next then return (a.next or math.huge) < (b.next or math.huge) end
    return (tonumber(a.id) or 0) < (tonumber(b.id) or 0)
  end)
  return items
end

local function waits(item) return not item.next and (item.pr or item.session) end

---Whether a session has a prompt for the end of this pull request. Settling the
---session on that merge would leave the prompt unsent.
---@param session Naive.Session
---@param url string
function M.awaits(session, url)
  if naive.g.schedules == false then return false end
  for _, item in ipairs(M.list(session)) do
    if item.pr and item.pr:lower() == url:lower() then return true end
  end
  return false
end

---What a session waits for, short enough for a list of sessions.
---@param session Naive.Session
function M.label(session)
  local names = {}
  for _, item in ipairs(M.list(session)) do
    if waits(item) then
      names[#names + 1] = item.pr and "#" .. item.pr:match(pull) or naive.str.truncate(item.title or "a session", 16)
    end
  end
  if #names == 0 then return "" end
  return "waits " .. names[1] .. (#names > 1 and " +" .. #names - 1 or "")
end

local function clock(text)
  local hour, minute = text:match("^(%d%d):(%d%d)$")
  hour, minute = tonumber(hour), tonumber(minute)
  assert(hour and hour < 24 and minute < 60, "Expected a local time as HH:MM")
  return hour, minute
end

---The next run after a moment, or nil once there is none.
---@param item table
---@param now integer
---@return integer?
function M.after(item, now)
  if item.every then
    -- Skip the runs that were missed while Naive was closed.
    local step = item.every * 60
    return item.next and item.next + step * math.max(1, (now - item.next) // step + 1) or now + step
  end
  if not item.time then return end
  local hour, minute = clock(item.time)
  local today = os.date("*t", now)
  for offset = 0, 7 do
    local at = os.time({ year = today.year, month = today.month, day = today.day + offset, hour = hour, min = minute })
    local day = (os.date("*t", at).wday + 5) % 7 + 1 -- Monday is 1.
    local allowed = not item.days
    for _, wanted in ipairs(item.days or {}) do allowed = allowed or wanted == day end
    if at > now and allowed then return at end
  end
end

-- Lookups that keep failing, by URL. The user may have removed the pull
-- request or signed out of GitHub.
---@type table<string, {count: integer, reason: string}>
local problems = {}
local checked = 0 -- When the last round of lookups started.

---@param item table
---@param ids boolean Name what it waits for as an agent has to, instead of as a person reads it.
local function trigger(item, ids)
  if item.every then return "every " .. item.every .. " minutes" end
  if item.time then return (item.days and "weekly" or "daily") .. " at " .. item.time end
  if item.pr then return "when " .. (ids and item.pr or "#" .. item.pr:match(pull)) .. " merges or closes" end
  if item.session then
    return "when " .. (ids and "session " .. item.session or item.title or "a session") .. " finishes a turn"
  end
  return "once"
end

local function describe(item, ids)
  local problem = waits(item) and item.pr and problems[item.pr]
  return { schedule_id = item.id, prompt = item.prompt, when = trigger(item, ids), days = item.days,
    next_run = item.next and os.date("%Y-%m-%d %H:%M", item.next) or nil,
    problem = problem and problem.reason or nil }
end

local function save(session, item, id)
  local fields = {}
  for _, key in ipairs({ "prompt", "every", "time", "days", "next", "pr", "session", "title", "running",
    "happened", "label" }) do
    fields[key] = item[key]
  end
  naive.sessions.set_link(session, prefix .. id, naive.json.encode(fields))
end

local tick
---@param seconds number
---@param keep? boolean Keep a detached workspace running. A closed one cannot send anything.
local function arm(seconds, keep)
  naive.defer(math.max(0, seconds) * 1000, tick, keep ~= false)
end

-- What a session waited for happened. Its prompt is due like any other, so it
-- still waits for a turn to end and survives a restart.
---@param id Naive.SessionId
---@param item table
---@param happened string Sentence for the agent.
---@param label string Name of the row in the transcript.
local function due(id, item, happened, label)
  item.next, item.happened, item.label = os.time(), happened, label
  save(id, item, item.id)
end

local function current(ctx)
  for _, session in ipairs(naive.sessions.list()) do
    if session.id == ctx.session then return session end
  end
  error("Unknown session")
end

---@param ctx Naive.AgentContext
---@param args {prompt: string, every_minutes?: integer, time?: string, days?: integer[], run_at?: string, pull_request?: string, session_id?: string}
function M.add(ctx, args)
  local session, now = current(ctx), os.time()
  assert(naive.g.schedules ~= false, "The user has disabled scheduled prompts")
  local chosen = 0
  for _, key in ipairs({ "every_minutes", "time", "run_at", "pull_request", "session_id" }) do
    if args[key] then chosen = chosen + 1 end
  end
  assert(chosen == 1, "Choose one of every_minutes, time, run_at, pull_request or session_id")
  assert(not args.days or args.time, "Days require a time")
  local item = { prompt = args.prompt }
  local note
  if args.every_minutes then
    assert(args.every_minutes > 0, "Expected at least one minute")
    item.every = args.every_minutes
    item.next = M.after(item, now)
  elseif args.time then
    for _, day in ipairs(args.days or {}) do
      assert(math.type(day) == "integer" and day >= 1 and day <= 7, "Expected days from 1 (Monday) to 7")
    end
    item.time, item.days = args.time, args.days and #args.days > 0 and args.days or nil
    item.next = assert(M.after(item, now))
  elseif args.pull_request then
    assert(naive.g.github ~= false, "The user has disabled GitHub checks")
    assert(#args.pull_request <= 512 and args.pull_request:match(pull),
      "Expected https://github.com/owner/repo/pull/number")
    item.pr = args.pull_request
    checked = 0 -- Look it up now. It may have merged already.
  elseif args.session_id then
    local target
    for _, other in ipairs(naive.sessions.list()) do
      if other.uuid == args.session_id then target = other end
    end
    assert(target, "Unknown session")
    assert(target.id ~= session.id, "Choose another session")
    item.session, item.title, item.running = target.uuid, target.title, target.busy or nil
    note = not target.busy and "That session is idle now, so this waits for the end of its next turn." or nil
  else
    local year, month, day, hour, minute = args.run_at:match("^(%d+)-(%d+)-(%d+)[ T](%d+):(%d+)$")
    assert(year, "Expected a local time as YYYY-MM-DD HH:MM")
    item.next = os.time({ year = tonumber(year), month = tonumber(month), day = tonumber(day),
      hour = tonumber(hour), min = tonumber(minute) })
    assert(item.next > now, "That time has passed")
  end
  local id = 1
  while session.links[prefix .. id] do id = id + 1 end
  item.id = tostring(id)
  save(session.id, item, item.id)
  arm(1)
  local reply = describe(item, true)
  if waits(item) then
    reply.note = note
    reply.next = "Naive sends you the prompt in a new message once that happens. Do not poll."
  end
  return reply
end

---@param ctx Naive.AgentContext
function M.show(ctx)
  local rows = naive.json.decode("[]")
  for _, item in ipairs(M.list(current(ctx))) do rows[#rows + 1] = describe(item, true) end
  return { schedules = rows, now = os.date("%Y-%m-%d %H:%M, %A") }
end

---@param ctx Naive.AgentContext
---@param args {schedule_id: string}
function M.cancel(ctx, args)
  assert(current(ctx).links[prefix .. args.schedule_id], "Unknown schedule in this session")
  naive.sessions.set_link(ctx.session, prefix .. args.schedule_id)
  return { schedule_id = args.schedule_id, cancelled = true }
end

local function find(id, schedule)
  for _, session in ipairs(naive.sessions.list({ writable = true })) do
    if session.id == id then return session, session.links[prefix .. schedule] and decode(session, prefix .. schedule) end
  end
end

local running = {}
local function run(id, schedule)
  if running[id] then return end
  running[id] = true
  local guard <close> = setmetatable({}, { __close = function() running[id] = nil end })
  if not naive.sessions.turns(id, { last = 1, items = 0 }) then naive.sessions.load(id) end
  local session, item = find(id, schedule)
  local now = os.time()
  if not session or not item or not item.next or item.next > now or session.busy then return end
  if not naive.sessions.turns(id, { last = 1, items = 0 }) then
    -- Try again later instead of losing a run to a slow provider.
    item.next = now + 300
    return save(id, item, schedule)
  end
  -- Record the run first. A prompt that fails must not repeat in a loop.
  item.next = M.after(item, now)
  if item.next then save(id, item, schedule) else naive.sessions.set_link(id, prefix .. schedule) end
  local intro = "Naive: scheduled prompt " .. schedule .. "." .. (item.happened and " " .. item.happened or "") .. "\n\n"
  naive.sessions.follow_up(id, intro .. item.prompt, {
    origin = { kind = "naive.schedule", data = { first = #intro + 1, label = item.label } },
  })
end

-- Nobody typed this prompt now, so it takes one row. A prompt that waited says
-- what happened.
naive.transcript.origins["naive.schedule"] = function(item, view)
  local data = item.data.origin.data
  local text = view.text():sub(data.first)
  local label = (data.label or "Scheduled") .. "  "
  local room = view.width - 2 * naive.transcript.gutter - naive.str.width(label) - 4
  return { ui.fold {
    key = "schedule",
    summary = {
      ui.span("◷ ", "info"), ui.span(label, "muted"),
      ui.span(naive.str.truncate((text:gsub("[%s%c]+", " ")), math.max(0, room)), "text"),
    },
    children = { ui.text(text, { key = "text", guide = "muted" }) },
  } }
end

local outcomes = { done = "completed", interrupted = "interrupted", error = "failed" }

-- A session that delegated tasks gets another turn with their results.
local function expects(sessions, id)
  for _, child in ipairs(sessions) do
    if child.parent == id and child.links["naive:report"] == "pending" then return true end
  end
  return false
end

-- What happened to a session, for the agent and for the row in the transcript.
---@param title? string
---@param uuid string
---@param what string
---@param short string
local function about(title, uuid, what, short)
  title = title and title:gsub("[%s%c]+", " ") or "Untitled session"
  return ('Session "%s" (session_id %s) %s.'):format(title, uuid, what), naive.str.truncate(title, 24) .. " · " .. short
end

---@param target Naive.Session
---@param outcome string
local function ended(target, outcome)
  local background = (target.background or 0) > 0 and ", with background work still running" or ""
  return about(target.title, target.uuid, "finished its turn: " .. outcome .. background, outcome)
end

---Run the prompts that waited for a turn of this session.
---@param target Naive.Session As it was when the turn ended.
---@param outcome Naive.Outcome
function M.finished(target, outcome)
  local sessions, found = naive.sessions.list({ writable = true }), false
  if outcome == "completed" and expects(sessions, target.id) then return end
  for _, session in ipairs(sessions) do
    for _, item in ipairs(M.list(session)) do
      if waits(item) and item.session == target.uuid then
        due(session.id, item, ended(target, outcome))
        found = true
      end
    end
  end
  if found then arm(1) end
end

---Run the prompts that waited for this pull request.
---@param url string
---@param merged boolean Whether it merged, instead of closing without that.
function M.resolved(url, merged)
  local found, number = false, url:match(pull)
  for _, session in ipairs(naive.sessions.list({ writable = true })) do
    for _, item in ipairs(M.list(session)) do
      if waits(item) and item.pr and item.pr:lower() == url:lower() then
        due(session.id, item, item.pr .. (merged and " was merged." or " was closed without merging."),
          "#" .. number .. (merged and " merged" or " closed"))
        found = true
      end
    end
  end
  if found then arm(1) end
end

-- One lookup at a time. GitHub only says whether a pull request changed when asked.
local polling = false
local function poll(urls)
  polling = true
  local function check(i)
    local url = urls[i]
    if not url then
      polling = false
      return tick()
    end
    naive.system({ "gh", "pr", "view", url, "--json", "state", "--jq", ".state" }, {
      cwd = "/", timeout = 15000, env = { GH_PROMPT_DISABLED = "1" },
    }, function(result)
      local state = not result.error and result.code == 0 and result.stdout:match("%u+")
      if state then
        problems[url] = nil
        if state ~= "OPEN" then M.resolved(url, state == "MERGED") end
      else
        local problem = problems[url] or { count = 0 }
        problem.count = problem.count + 1
        problem.reason = result.error or (result.stderr or ""):match("[^\r\n]+") or "PR lookup failed"
        problems[url] = problem
        if problem.count == 3 then naive.notify("Cannot check " .. url .. " · " .. problem.reason) end
      end
      check(i + 1)
    end)
  end
  check(1)
end

-- A turn can end without its event, for example across a restart.
---@return boolean changed
local function follow(session, item, sessions)
  local target
  for _, other in ipairs(sessions) do
    if other.uuid == item.session then target = other end
  end
  if not target then
    due(session.id, item, about(item.title, item.session, "no longer exists", "deleted"))
    return true
  end
  if target.busy and not item.running then
    item.running = true
    save(session.id, item, item.id)
  elseif not target.busy and item.running and outcomes[target.status]
    and not (target.status == "done" and expects(sessions, target.id)) then
    due(session.id, item, ended(target, outcomes[target.status]))
    return true
  end
  return false
end

function tick()
  if naive.g.schedules == false then return end
  local now, nearest, keep = os.time(), nil, false
  local urls, seen = {}, {}
  local sessions = naive.sessions.list({ writable = true })
  local everyone = naive.sessions.list()
  for _, session in ipairs(sessions) do
    -- Settled work is over. Reopening the session resumes its schedules.
    if session.stage ~= "settled" then
      for _, item in ipairs(M.list(session)) do
        if item.session and waits(item) then
          if follow(session, item, everyone) then nearest, keep = math.min(nearest or 1, 1), true end
        elseif item.pr and waits(item) then
          if not seen[item.pr] and naive.g.github ~= false then
            seen[item.pr] = true
            urls[#urls + 1] = item.pr
            -- A pull request that cannot be read must not keep the workspace up forever.
            keep = keep or (problems[item.pr] and problems[item.pr].count or 0) < 3
          end
        elseif item.next <= now then
          keep, nearest = true, math.min(nearest or 5, 5)
          if not session.busy then
            naive.defer(0, function() run(session.id, item.id) end, true)
            break
          end
        else
          keep = true
          nearest = math.min(nearest or 60, item.next - now)
        end
      end
    elseif #M.list(session) > 0 then
      keep = true
      nearest = nearest or 60
    end
  end
  if #urls > 0 then
    table.sort(urls)
    if not polling and now >= checked + M.poll_seconds then
      checked = now
      poll(urls)
    end
    nearest = math.min(nearest or 60, math.max(1, checked + M.poll_seconds - now))
  end
  if nearest then arm(nearest, keep) end
end

function M.pick()
  local items = {}
  for _, session in ipairs(naive.sessions.list()) do
    for _, item in ipairs(M.list(session)) do items[#items + 1] = { session = session, item = item } end
  end
  -- The prompt alone does not say whose it is or what it waits for.
  local function detail(entry)
    local info = describe(entry.item, false)
    return info.when .. (info.next_run and " · next " .. info.next_run or "")
      .. (info.problem and " · " .. info.problem or "")
  end
  naive.ui.select(items, {
    header = "Scheduled prompts", empty = "No scheduled prompts", action = "delete",
    format_item = function(entry) return (entry.item.prompt:gsub("%s+", " ")), detail(entry) end,
    preview = function(entry)
      return (entry.session.title or "Untitled session") .. "\n" .. detail(entry) .. "\n\n" .. entry.item.prompt
    end,
  }, function(entry)
    if not entry then return end
    naive.sessions.set_link(entry.session.id, prefix .. entry.item.id)
    naive.notify("Schedule deleted")
  end)
end

-- Also picks up saved schedules after a restart. Nothing runs without one.
local group = naive.group("schedules", { clear = true })
group:on("session.enter", function() tick() end, { desc = "Resume scheduled prompts" })
group:on("session.finish", function(event)
  if naive.g.schedules ~= false then M.finished(event.session, event.outcome) end
end, { desc = "Run prompts that waited for a turn" })
-- The session that owns the pull request already knows. Do not wait for a lookup.
group:on("github.merged", function(event)
  if naive.g.schedules == false then return end
  for _, url in ipairs(event.urls) do M.resolved(url, true) end
end, { desc = "Run prompts that waited for a merge" })
return M
