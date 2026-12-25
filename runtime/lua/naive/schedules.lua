-- Send a prompt to a session later, repeatedly or once something that it
-- waits for happens. Each schedule is a link of its session, so it survives a
-- restart and goes away with the session.
local ui = require("naive.ui")

---What a prompt can wait for. A trigger reports it with `happened`.
---@class Naive.ScheduleTrigger
---@field describe fun(item: Naive.Schedule, ids: boolean): string When the prompt runs, as in "when #12 merges". With ids, name things as an agent has to.
---@field argument? string Describes the `schedule_prompt` argument that has the trigger's name. Without one, only `wait` starts it.
---@field start? fun(session: Naive.Session, value: any): {key: string, name?: string, state?: table, note?: string} Check that argument for the session that asks. Raise to refuse it.
---@field problem? fun(item: Naive.Schedule): string? Why it cannot tell yet.
---@field watch? fun(waits: Naive.Schedule[], now: integer): integer?, boolean? Look for what no event reports, among the waits of sessions that are not settled. Returns the seconds until the next look and whether a detached workspace stays up for it.

---@class Naive.Schedule
---@field id string
---@field prompt string
---@field next? integer When it runs. A wait has none until what it waits for happens.
---@field on? string Name of the trigger that it waits for.
---@field key? string What it waits for, as the trigger names it.
---@field name? string The same for a person, short enough for the sidebar.
---@field state? table What the trigger remembers. Record a change with `save`.
---@field session? Naive.Session Whose it is, for a trigger that watches.

local M = {
  ---@type table<string, Naive.ScheduleTrigger>
  triggers = {},
}
local prefix = "naive:schedule:"

local function decode(session, key)
  if key:sub(1, #prefix) ~= prefix then return end
  local ok, item = pcall(naive.json.decode, session.links[key])
  if ok and type(item) == "table" and type(item.prompt) == "string"
    and (type(item.next) == "number" or type(item.on) == "string") then
    item.id = key:sub(#prefix + 1)
    return item
  end
end

---In the order they run. Those that still wait come last.
---@param session Naive.Session
---@return Naive.Schedule[]
function M.list(session)
  local items = {}
  for key in pairs(session.links) do items[#items + 1] = decode(session, key) end
  table.sort(items, function(a, b)
    if a.next ~= b.next then return (a.next or math.huge) < (b.next or math.huge) end
    return (tonumber(a.id) or 0) < (tonumber(b.id) or 0)
  end)
  return items
end

local function waits(item) return not item.next and item.on ~= nil end

---What a session waits for, short enough for a list of sessions.
---@param session Naive.Session
function M.label(session)
  local names = {}
  for _, item in ipairs(M.list(session)) do
    if waits(item) then names[#names + 1] = naive.str.truncate(item.name or item.key or item.on, 16) end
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

---@param item Naive.Schedule
---@param ids boolean Name what it waits for as an agent has to, instead of as a person reads it.
local function when(item, ids)
  if item.every then return "every " .. item.every .. " minutes" end
  if item.time then return (item.days and "weekly" or "daily") .. " at " .. item.time end
  if not item.on then return "once" end
  local trigger = M.triggers[item.on]
  -- The plugin that started it may be gone. It can still be deleted.
  return trigger and trigger.describe(item, ids) or "when " .. (item.name or item.key or item.on) .. " happens"
end

local function describe(item, ids)
  local trigger = waits(item) and M.triggers[item.on]
  return { schedule_id = item.id, prompt = item.prompt, when = when(item, ids), days = item.days,
    next_run = item.next and os.date("%Y-%m-%d %H:%M", item.next) or nil,
    problem = trigger and trigger.problem and trigger.problem(item) or nil }
end

---Record a change to a schedule, such as what its trigger remembers.
---@param session Naive.SessionId
---@param item Naive.Schedule
function M.save(session, item)
  local fields = {}
  for _, key in ipairs({ "prompt", "every", "time", "days", "next", "on", "key", "name", "state",
    "happened", "label" }) do
    fields[key] = item[key]
  end
  naive.sessions.set_link(session, prefix .. item.id, naive.json.encode(fields))
end

local tick
---@param seconds number
---@param keep? boolean Keep a detached workspace running. A closed one cannot send anything.
local function arm(seconds, keep)
  naive.defer(math.max(0, seconds) * 1000, tick, keep ~= false)
end

local function create(session, item)
  local id = 1
  while session.links[prefix .. id] do id = id + 1 end
  item.id = tostring(id)
  M.save(session.id, item)
  arm(1)
  return describe(item, true)
end

---Hold a prompt of a session until `happened` reports what it waits for.
---@param id Naive.SessionId
---@param opts {prompt: string, on: string, key: string, name?: string, state?: table}
---@return table schedule As `list_schedules` returns it.
function M.wait(id, opts)
  assert(naive.g.schedules ~= false, "The user has disabled scheduled prompts")
  assert(type(opts.prompt) == "string" and type(opts.on) == "string" and type(opts.key) == "string",
    "Expected a prompt, a trigger and what to wait for")
  for _, session in ipairs(naive.sessions.list()) do
    if session.id == id then
      return create(session, { prompt = opts.prompt, on = opts.on, key = opts.key, name = opts.name, state = opts.state })
    end
  end
  error("Unknown session")
end

-- A wait that happened during a pass still has to run after it.
local woke = false

---Run the prompts that waited for something. Each one is due like any other
---schedule from then on, so it still waits for a turn to end and survives a restart.
---@param on string Name of the trigger.
---@param match string|fun(item: Naive.Schedule, session: Naive.Session): boolean Their key, or which of them.
---@param happened string Tells the agent what happened, as a sentence.
---@param label? string Names the row in the transcript.
---@return integer count
function M.happened(on, match, happened, label)
  local count = 0
  for _, session in ipairs(naive.sessions.list({ writable = true })) do
    for _, item in ipairs(M.list(session)) do
      local wanted = type(match) == "function" and match or function() return item.key == match end
      if waits(item) and item.on == on and wanted(item, session) then
        item.next, item.happened, item.label = os.time(), happened, label
        M.save(session.id, item)
        count = count + 1
      end
    end
  end
  if count > 0 then
    woke = true
    arm(1)
  end
  return count
end

local function current(ctx)
  for _, session in ipairs(naive.sessions.list()) do
    if session.id == ctx.session then return session end
  end
  error("Unknown session")
end

---@param ctx Naive.AgentContext
---@param args {prompt: string, every_minutes?: integer, time?: string, days?: integer[], run_at?: string, [string]: any}
function M.add(ctx, args)
  local session, now = current(ctx), os.time()
  assert(naive.g.schedules ~= false, "The user has disabled scheduled prompts")
  local names, started = { "every_minutes", "time", "run_at" }, {}
  for name, trigger in pairs(M.triggers) do
    if trigger.start then started[#started + 1] = name end
  end
  table.sort(started)
  table.move(started, 1, #started, #names + 1, names)
  local chosen = {}
  for _, name in ipairs(names) do
    if args[name] ~= nil then chosen[#chosen + 1] = name end
  end
  assert(#chosen == 1, "Choose one of " .. table.concat(names, ", ", 1, #names - 1) .. " or " .. names[#names])
  assert(not args.days or args.time, "Days require a time")
  local trigger = M.triggers[chosen[1]]
  if trigger then
    local wait = trigger.start(session, args[chosen[1]])
    local reply = create(session, {
      prompt = args.prompt, on = chosen[1], key = wait.key, name = wait.name, state = wait.state,
    })
    reply.note = wait.note
    reply.next = "Naive sends you the prompt in a new message once that happens. Do not poll."
    return reply
  end
  local item = { prompt = args.prompt }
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
  else
    local year, month, day, hour, minute = args.run_at:match("^(%d+)-(%d+)-(%d+)[ T](%d+):(%d+)$")
    assert(year, "Expected a local time as YYYY-MM-DD HH:MM")
    item.next = os.time({ year = tonumber(year), month = tonumber(month), day = tonumber(day),
      hour = tonumber(hour), min = tonumber(minute) })
    assert(item.next > now, "That time has passed")
  end
  return create(session, item)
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
    return M.save(id, item)
  end
  -- Record the run first. A prompt that fails must not repeat in a loop.
  item.next = M.after(item, now)
  if item.next then M.save(id, item) else naive.sessions.set_link(id, prefix .. schedule) end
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

-- A trigger that fails must not stop the other schedules. Say so once.
local broken = {}

function tick()
  if naive.g.schedules == false then return end
  local now, nearest, keep = os.time(), nil, false
  local function within(seconds, hold)
    nearest, keep = math.min(nearest or seconds, seconds), keep or hold
  end
  woke = false
  local waiting, names = {}, {}
  for _, session in ipairs(naive.sessions.list({ writable = true })) do
    -- Settled work is over. Reopening the session resumes its schedules.
    if session.stage ~= "settled" then
      for _, item in ipairs(M.list(session)) do
        if waits(item) then
          item.session = session
          if not waiting[item.on] then
            waiting[item.on] = {}
            names[#names + 1] = item.on
          end
          table.insert(waiting[item.on], item)
        elseif item.next <= now then
          within(5, true)
          if not session.busy then
            naive.defer(0, function() run(session.id, item.id) end, true)
            break
          end
        else
          within(math.min(60, item.next - now), true)
        end
      end
    elseif #M.list(session) > 0 then
      within(60, true)
    end
  end
  table.sort(names)
  for _, name in ipairs(names) do
    local trigger = M.triggers[name]
    if trigger and trigger.watch then
      local ok, seconds, hold = pcall(trigger.watch, waiting[name], now)
      if ok and seconds then
        within(math.max(1, seconds), hold ~= false)
      elseif not ok and not broken[name] then
        broken[name] = true
        naive.notify("Schedule trigger " .. name .. " failed · " .. tostring(seconds))
      end
    end
  end
  if woke then within(1, true) end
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
naive.group("schedules", { clear = true }):on("session.enter", function() tick() end, { desc = "Resume scheduled prompts" })
return M
