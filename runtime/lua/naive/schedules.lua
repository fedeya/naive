-- Send a prompt to a session later, repeatedly or once something that it
-- waits for happens. Each schedule is a link of its session, so it survives a
-- restart and goes away with the session.
local ui = require("naive.ui")

---@class Naive.Schedule
---@field id string
---@field prompt string
---@field next? integer When it runs. A wait has none until what it waits for happens.
---@field on? string What kind of thing it waits for, named by the plugin that watches it.
---@field key? string Which one, as that plugin names it.
---@field name? string The same for a person, short enough for the sidebar.
---@field when? string When it runs, as in "when #12 merges".
---@field state? table What the plugin remembers. Record a change with `save`.
---@field problem? string Why nobody can tell yet whether it happened.
---@field session? Naive.Session Whose it is, in `waiting`.

local M = {}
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

local function describe(item)
  local when = item.every and "every " .. item.every .. " minutes"
    or item.time and (item.days and "weekly" or "daily") .. " at " .. item.time
    or item.on and (item.when or "when " .. (item.name or item.key or item.on) .. " happens") or "once"
  return { schedule_id = item.id, prompt = item.prompt, when = when, days = item.days,
    next_run = item.next and os.date("%Y-%m-%d %H:%M", item.next) or nil,
    problem = waits(item) and item.problem or nil }
end

---Record a change to a schedule, such as what the plugin that watches it remembers.
---@param session Naive.SessionId
---@param item Naive.Schedule
function M.save(session, item)
  local fields = {}
  for _, key in ipairs({ "prompt", "every", "time", "days", "next", "on", "key", "name", "when", "state",
    "problem", "happened", "label" }) do
    fields[key] = item[key]
  end
  naive.sessions.set_link(session, prefix .. item.id, naive.json.encode(fields))
end

local tick
local function arm(seconds)
  -- Keep a detached workspace running. A closed one cannot send anything.
  naive.defer(math.max(0, seconds) * 1000, tick, true)
end

local function create(session, item)
  local id = 1
  while session.links[prefix .. id] do id = id + 1 end
  item.id = tostring(id)
  M.save(session.id, item)
  arm(1)
  return describe(item)
end

---Hold a prompt of a session until `happened` reports what it waits for.
---@param id Naive.SessionId
---@param opts {prompt: string, on: string, key: string, name?: string, when?: string, state?: table}
---@return table schedule As `list_schedules` returns it.
function M.wait(id, opts)
  assert(naive.g.schedules ~= false, "The user has disabled scheduled prompts")
  assert(type(opts.prompt) == "string" and type(opts.on) == "string" and type(opts.key) == "string",
    "Expected a prompt, what kind of thing to wait for and which one")
  for _, session in ipairs(naive.sessions.list()) do
    if session.id == id then
      local reply = create(session, {
        prompt = opts.prompt, on = opts.on, key = opts.key, name = opts.name, when = opts.when, state = opts.state,
      })
      reply.next = "Naive sends you the prompt in a new message once that happens. Do not poll."
      return reply
    end
  end
  error("Unknown session")
end

---The prompts that still wait for a kind of thing, each with its `session`.
---Settled sessions are left out, because their schedules are paused.
---@param on string
---@return Naive.Schedule[]
function M.waiting(on)
  local items = {}
  for _, session in ipairs(naive.sessions.list({ writable = true })) do
    if session.stage ~= "settled" then
      for _, item in ipairs(M.list(session)) do
        if waits(item) and item.on == on then
          item.session = session
          items[#items + 1] = item
        end
      end
    end
  end
  return items
end

---Run the prompts that waited for something. Each one is due like any other
---schedule from then on, so it still waits for a turn to end and survives a restart.
---@param on string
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
  if count > 0 then arm(1) end
  return count
end

local function current(ctx)
  for _, session in ipairs(naive.sessions.list()) do
    if session.id == ctx.session then return session end
  end
  error("Unknown session")
end

---@param ctx Naive.AgentContext
---@param args {prompt: string, every_minutes?: integer, time?: string, days?: integer[], run_at?: string}
function M.add(ctx, args)
  local session, now = current(ctx), os.time()
  assert(naive.g.schedules ~= false, "The user has disabled scheduled prompts")
  assert((args.every_minutes and 1 or 0) + (args.time and 1 or 0) + (args.run_at and 1 or 0) == 1,
    "Choose every_minutes, time or run_at")
  assert(not args.days or args.time, "Days require a time")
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
  for _, item in ipairs(M.list(current(ctx))) do rows[#rows + 1] = describe(item) end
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

function tick()
  if naive.g.schedules == false then return end
  local now, nearest = os.time(), nil
  for _, session in ipairs(naive.sessions.list({ writable = true })) do
    for _, item in ipairs(M.list(session)) do
      -- Whoever watches a wait reports it with `happened`. It has no time before.
      if not item.next then break end
      if session.stage == "settled" then
        -- Settled work is over. Reopening the session resumes its schedules.
        nearest = nearest or 60
        break
      elseif item.next > now then
        nearest = math.min(nearest or 60, item.next - now)
      else
        nearest = math.min(nearest or 5, 5)
        if not session.busy then
          naive.defer(0, function() run(session.id, item.id) end, true)
          break
        end
      end
    end
  end
  if nearest then arm(nearest) end
end

function M.pick()
  local items = {}
  for _, session in ipairs(naive.sessions.list()) do
    for _, item in ipairs(M.list(session)) do items[#items + 1] = { session = session, item = item } end
  end
  -- The prompt alone does not say whose it is or what it waits for.
  local function detail(entry)
    local info = describe(entry.item)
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
