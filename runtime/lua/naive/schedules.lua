-- Send a prompt to a session later or repeatedly. Each schedule is a link of
-- its session, so it survives a restart and goes away with the session.
local ui = require("naive.ui")
local M = {}
local prefix = "naive:schedule:"

local function decode(session, key)
  if key:sub(1, #prefix) ~= prefix then return end
  local ok, item = pcall(naive.json.decode, session.links[key])
  if ok and type(item) == "table" and type(item.next) == "number" and type(item.prompt) == "string" then
    item.id = key:sub(#prefix + 1)
    return item
  end
end

---@param session Naive.Session
function M.list(session)
  local items = {}
  for key in pairs(session.links) do items[#items + 1] = decode(session, key) end
  table.sort(items, function(a, b) return a.next < b.next end)
  return items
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
    or item.time and (item.days and "weekly" or "daily") .. " at " .. item.time or "once"
  return { schedule_id = item.id, prompt = item.prompt, when = when, days = item.days,
    next_run = os.date("%Y-%m-%d %H:%M", item.next) }
end

local function save(session, item, id)
  local fields = {}
  for _, key in ipairs({ "prompt", "every", "time", "days", "next" }) do fields[key] = item[key] end
  naive.sessions.set_link(session, prefix .. id, naive.json.encode(fields))
end

local tick
local function arm(seconds)
  -- Keep a detached workspace running. A closed one cannot send anything.
  naive.defer(math.max(0, seconds) * 1000, tick, true)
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
  local id = 1
  while session.links[prefix .. id] do id = id + 1 end
  item.id = tostring(id)
  save(session.id, item, item.id)
  arm(1)
  return describe(item)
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
  if not session or not item or item.next > now or session.busy then return end
  if not naive.sessions.turns(id, { last = 1, items = 0 }) then
    -- Try again later instead of losing a run to a slow provider.
    item.next = now + 300
    return save(id, item, schedule)
  end
  -- Record the run first. A prompt that fails must not repeat in a loop.
  item.next = M.after(item, now)
  if item.next then save(id, item, schedule) else naive.sessions.set_link(id, prefix .. schedule) end
  local intro = "Naive: scheduled prompt " .. schedule .. ".\n\n"
  naive.sessions.follow_up(id, intro .. item.prompt, {
    origin = { kind = "naive.schedule", data = { first = #intro + 1 } },
  })
end

-- Nobody typed this prompt now, so it takes one row.
naive.transcript.origins["naive.schedule"] = function(item, view)
  local text = view.text():sub(item.data.origin.data.first)
  local label = "Scheduled  "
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
    -- Settled work is over. Reopening the session resumes its schedules.
    if session.stage ~= "settled" then
      for _, item in ipairs(M.list(session)) do
        if item.next <= now then
          if not session.busy then
            naive.defer(0, function() run(session.id, item.id) end, true)
            nearest = 5
            break
          end
          nearest = 5
        else
          nearest = math.min(nearest or 60, item.next - now)
        end
      end
    elseif #M.list(session) > 0 then
      nearest = nearest or 60
    end
  end
  if nearest then arm(nearest) end
end

function M.pick()
  local items = {}
  for _, session in ipairs(naive.sessions.list()) do
    for _, item in ipairs(M.list(session)) do items[#items + 1] = { session = session, item = item } end
  end
  naive.ui.select(items, {
    header = "Scheduled prompts", empty = "No scheduled prompts", action = "delete",
    format_item = function(entry)
      local info = describe(entry.item)
      return (entry.item.prompt:gsub("%s+", " ")), info.when .. " · next " .. info.next_run
    end,
    preview = function(entry) return entry.item.prompt end,
  }, function(entry)
    if not entry then return end
    naive.sessions.set_link(entry.session.id, prefix .. entry.item.id)
    naive.notify("Schedule deleted")
  end)
end

-- Also picks up saved schedules after a restart. Nothing runs without one.
naive.group("schedules", { clear = true }):on("session.enter", function() tick() end, { desc = "Resume scheduled prompts" })
return M
