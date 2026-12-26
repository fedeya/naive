-- Do something for a session later, repeatedly or once something that it waits
-- for happens. What to do is an action that a plugin registers, such as sending
-- a prompt. Each schedule is a link of its session, so it survives a restart
-- and goes away with the session.

---What a schedule does when it is due.
---@class Naive.ScheduleAction
---@field run fun(entry: Naive.Schedule, session: Naive.Session): integer? Do it. Return the seconds to try again in, for a run that could not happen yet.
---@field ready? fun(entry: Naive.Schedule, session: Naive.Session): boolean Whether it can run now, such as between turns. Asked again every few seconds.
---@field describe? fun(entry: Naive.Schedule): string What it does, for `:schedules`.

---What a schedule waits for. The plugin that watches it reports it with `happened`.
---@class Naive.ScheduleWait
---@field on string What kind of thing, named by that plugin.
---@field key string Which one, as that plugin names it.
---@field name? string The same for a person, short enough for the sidebar.
---@field when? string When it runs, as in "when #12 merges".
---@field state? table What the plugin wants back after a restart. Record a change with `save`.
---@field problem? string Why nobody can tell yet whether it happened.

---@class Naive.Schedule
---@field id string
---@field action string Name of a registered action.
---@field args table What the action needs, as JSON.
---@field every? integer Minutes between runs.
---@field time? string Local HH:MM of each run.
---@field days? integer[] From 1 for Monday to 7. Every day without them.
---@field next? integer When it runs. A wait has none until what it waits for happens.
---@field wait? Naive.ScheduleWait
---@field event? table What happened, as `happened` reported it.
---@field session? Naive.Session Whose it is, in `waiting`.

local M = {}
local prefix = "naive:schedule:"
---@type table<string, Naive.ScheduleAction>
local actions = {}

---Whether the schedules of a session rest. Settled work is over, and reopening
---the session resumes them.
---@param session Naive.Session
function M.paused(session) return session.stage == "settled" end

local function decode(session, key)
  if key:sub(1, #prefix) ~= prefix then return end
  local ok, entry = pcall(naive.json.decode, session.links[key])
  if not ok or type(entry) ~= "table" then return end
  local wait = type(entry.wait) == "table" and entry.wait or nil
  if type(entry.action) == "string"
    and (type(entry.next) == "number" or wait and type(wait.on) == "string" and type(wait.key) == "string") then
    entry.id, entry.wait = key:sub(#prefix + 1), wait
    entry.args = type(entry.args) == "table" and entry.args or {}
    return entry
  end
end

---In the order they run. Those that still wait come last.
---@param session Naive.Session
---@return Naive.Schedule[]
function M.list(session)
  local links = session.links
  if not links or not next(links) then return {} end
  local entries = {}
  for key in pairs(links) do
    local entry = decode(session, key)
    if entry then entries[#entries + 1] = entry end
  end
  if #entries > 1 then
    table.sort(entries, function(a, b)
      if a.next ~= b.next then return (a.next or math.huge) < (b.next or math.huge) end
      return (tonumber(a.id) or 0) < (tonumber(b.id) or 0)
    end)
  end
  return entries
end

---What a session waits for, short enough for a list of sessions.
---@param session Naive.Session
function M.label(session)
  local names = {}
  for _, entry in ipairs(M.list(session)) do
    if not entry.next then names[#names + 1] = naive.str.truncate(entry.wait.name or entry.wait.key, 16) end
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
---@param entry table
---@param now integer
---@return integer?
function M.after(entry, now)
  if entry.every then
    -- Skip the runs that were missed while Naive was closed.
    local step = entry.every * 60
    return entry.next and entry.next + step * math.max(1, (now - entry.next) // step + 1) or now + step
  end
  if not entry.time then return end
  local hour, minute = clock(entry.time)
  local today = os.date("*t", now)
  for offset = 0, 7 do
    local at = os.time({ year = today.year, month = today.month, day = today.day + offset, hour = hour, min = minute })
    local day = (os.date("*t", at).wday + 5) % 7 + 1 -- Monday is 1.
    local allowed = not entry.days
    for _, wanted in ipairs(entry.days or {}) do allowed = allowed or wanted == day end
    if at > now and allowed then return at end
  end
end

---What a schedule does, when it runs and why it cannot yet, for a list.
---@param entry Naive.Schedule
function M.describe(entry)
  local action, wait = actions[entry.action], entry.wait
  local when = entry.every and "every " .. entry.every .. " minutes"
    or entry.time and (entry.days and "weekly" or "daily") .. " at " .. entry.time
    or wait and (wait.when or "when " .. (wait.name or wait.key) .. " happens") or "once"
  return {
    schedule_id = entry.id, action = entry.action,
    what = action and action.describe and action.describe(entry) or entry.action,
    when = when, days = entry.days,
    next_run = entry.next and os.date("%Y-%m-%d %H:%M", entry.next) or nil,
    problem = not entry.next and wait.problem or nil,
  }
end

---Record a change to a schedule, such as what the plugin that watches it remembers.
---@param session Naive.SessionId
---@param entry Naive.Schedule
function M.save(session, entry)
  local fields = {}
  for _, key in ipairs({ "action", "args", "every", "time", "days", "next", "wait", "event" }) do
    fields[key] = entry[key]
  end
  naive.sessions.set_link(session, prefix .. entry.id, naive.json.encode(fields))
end

---@param session Naive.SessionId
---@param id string
---@return boolean found
function M.cancel(session, id)
  for _, owner in ipairs(naive.sessions.list({ link_prefix = prefix })) do
    if owner.id == session and owner.links[prefix .. id] then
      naive.sessions.set_link(session, prefix .. id)
      return true
    end
  end
  return false
end

local function arm(seconds)
  -- A client only records a schedule. The daemon runs it.
  if naive.role == "client" then return naive.bridge.emit("naive.schedules.check") end
  -- Keep a detached workspace running. A closed one cannot do anything.
  naive.defer(math.max(0, seconds) * 1000, M.check, true)
end

---Say what the schedules of an action do. Registering a name again replaces it.
---Schedules that were due before a plugin loaded run at the next `check`.
---@param name string Saved with each schedule, so keep it across versions.
---@param action Naive.ScheduleAction
function M.register(name, action)
  assert(type(name) == "string" and name ~= "" and type(action) == "table" and type(action.run) == "function",
    "Expected a name and an action with run")
  -- A client lists and adds schedules, so it keeps the name and the description.
  actions[name] = naive.role == "client" and { describe = action.describe } or action
end

---Do something for a session at a time, repeatedly or once something happens.
---@param id Naive.SessionId The session that owns it. Its end is the schedule's end.
---@param spec {action: string, args?: table, every?: integer, time?: string, days?: integer[], at?: integer, wait?: Naive.ScheduleWait} Exactly one of every (minutes), time (local HH:MM, on the given days), at (Unix seconds) or wait.
---@return Naive.Schedule
function M.add(id, spec)
  assert(naive.g.schedules ~= false, "The user has disabled schedules")
  assert(actions[spec.action], "Unknown action: " .. tostring(spec.action))
  assert((spec.every and 1 or 0) + (spec.time and 1 or 0) + (spec.at and 1 or 0) + (spec.wait and 1 or 0) == 1,
    "Choose one of every, time, at or wait")
  assert(not spec.days or spec.time, "Days require a time")
  local session
  for _, other in ipairs(naive.sessions.list()) do
    if other.id == id then session = other end
  end
  assert(session, "Unknown session")
  local now = os.time()
  local entry = { action = spec.action, args = spec.args or {} }
  if spec.every then
    assert(math.type(spec.every) == "integer" and spec.every > 0, "Expected at least one minute")
    entry.every = spec.every
    entry.next = M.after(entry, now)
  elseif spec.time then
    for _, day in ipairs(spec.days or {}) do
      assert(math.type(day) == "integer" and day >= 1 and day <= 7, "Expected days from 1 (Monday) to 7")
    end
    entry.time, entry.days = spec.time, spec.days and #spec.days > 0 and spec.days or nil
    entry.next = assert(M.after(entry, now))
  elseif spec.at then
    assert(math.type(spec.at) == "integer" and spec.at > now, "That time has passed")
    entry.next = spec.at
  else
    local wait = spec.wait
    assert(type(wait) == "table" and type(wait.on) == "string" and type(wait.key) == "string",
      "Expected what kind of thing to wait for and which one")
    entry.wait = { on = wait.on, key = wait.key, name = wait.name, when = wait.when, state = wait.state }
  end
  local number = 1
  while session.links[prefix .. number] do number = number + 1 end
  entry.id = tostring(number)
  M.save(id, entry)
  arm(1)
  return entry
end

---The schedules that still wait for a kind of thing, each with its `session`,
---for a plugin that has to ask or look. Those of paused sessions are left out.
---@param on string
---@return Naive.Schedule[]
function M.waiting(on)
  local entries = {}
  for _, session in ipairs(naive.sessions.list({ writable = true, link_prefix = prefix })) do
    if not M.paused(session) then
      for _, entry in ipairs(M.list(session)) do
        if not entry.next and entry.wait.on == on then
          entry.session = session
          entries[#entries + 1] = entry
        end
      end
    end
  end
  return entries
end

---Run the schedules that waited for something. Each one is due like any other
---from then on, so it survives a restart and runs when its action is ready.
---@param on string
---@param match string|fun(entry: Naive.Schedule, session: Naive.Session): boolean Their key, or which of them.
---@param event? table What happened, as JSON for the action.
---@return integer count
function M.happened(on, match, event)
  local count = 0
  for _, session in ipairs(naive.sessions.list({ writable = true, link_prefix = prefix })) do
    for _, entry in ipairs(M.list(session)) do
      local wanted = type(match) == "function" and match or function() return entry.wait.key == match end
      if not entry.next and entry.wait.on == on and wanted(entry, session) then
        entry.next, entry.event = os.time(), event or {}
        M.save(session.id, entry)
        count = count + 1
      end
    end
  end
  if count > 0 then arm(1) end
  return count
end

local function find(id, schedule)
  for _, session in ipairs(naive.sessions.list({ writable = true, link_prefix = prefix })) do
    if session.id == id then return session, session.links[prefix .. schedule] and decode(session, prefix .. schedule) end
  end
end

local running = {}
local function run(id, schedule)
  if running[id] then return end
  running[id] = true
  local guard <close> = setmetatable({}, { __close = function() running[id] = nil end })
  local session, entry = find(id, schedule)
  local action, now = entry and actions[entry.action], os.time()
  if not session or not action or not entry.next or entry.next > now or M.paused(session) then return end
  -- Record the run first. An action that fails must not repeat in a loop.
  local event = entry.event
  entry.next, entry.event = M.after(entry, now), nil
  if entry.next then M.save(id, entry) else naive.sessions.set_link(id, prefix .. schedule) end
  entry.event = event
  local again = action.run(entry, session)
  if type(again) == "number" then
    -- It could not happen yet, so it is still due.
    entry.next = os.time() + again
    M.save(id, entry)
  end
end

---Run what is due and set the timer for what comes next. Naive does this when
---a session opens, when a schedule changes and when the timer fires.
function M.check()
  if naive.g.schedules == false then return end
  if naive.role == "client" then return naive.bridge.emit("naive.schedules.check") end
  local now, nearest = os.time(), nil
  for _, session in ipairs(naive.sessions.list({ writable = true, link_prefix = prefix })) do
    for _, entry in ipairs(M.list(session)) do
      -- Whoever watches a wait reports it with `happened`. It has no time before.
      if not entry.next then break end
      if M.paused(session) then
        nearest = nearest or 60
        break
      end
      local action = actions[entry.action]
      if entry.next > now then
        nearest = math.min(nearest or 60, entry.next - now)
      elseif action then
        nearest = math.min(nearest or 5, 5)
        if not action.ready or action.ready(entry, session) then
          naive.defer(0, function() run(session.id, entry.id) end, true)
          break
        end
      end
      -- A schedule whose plugin is gone stays listed. It runs once the action registers again.
    end
  end
  if nearest then arm(nearest) end
end

function M.pick()
  local rows = {}
  for _, session in ipairs(naive.sessions.list({ link_prefix = prefix })) do
    for _, entry in ipairs(M.list(session)) do rows[#rows + 1] = { session = session, entry = entry } end
  end
  -- What it does alone does not say whose it is or when it runs.
  local function detail(info)
    return info.when .. (info.next_run and " · next " .. info.next_run or "")
      .. (info.problem and " · " .. info.problem or "")
  end
  naive.ui.select(rows, {
    header = "Schedules", empty = "No schedules", action = "delete",
    format_item = function(row)
      local info = M.describe(row.entry)
      return (info.what:gsub("%s+", " ")), detail(info)
    end,
    preview = function(row)
      local info = M.describe(row.entry)
      return (row.session.title or "Untitled session") .. "\n" .. detail(info) .. "\n\n" .. info.what
    end,
  }, function(row)
    if not row then return end
    M.cancel(row.session.id, row.entry.id)
    naive.notify("Schedule deleted")
  end)
end

-- Also picks up saved schedules after a restart. Nothing runs without one.
local group = naive.group("schedules", { clear = true, role = "daemon" })
group:on("session.enter", function() M.check() end, { desc = "Resume schedules" })
group:on("daemon.start", function() M.check() end, { desc = "Resume schedules" })
naive.on_daemon(function() naive.bridge.on("naive.schedules.check", function() M.check() end) end)
return M
