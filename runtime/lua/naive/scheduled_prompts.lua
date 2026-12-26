-- Send a prompt to a session when one of its schedules is due. This is the
-- action that agents schedule with `schedule_prompt`.
local schedules = require("naive.schedules")
local M = {}

---Start a turn in an idle session, for an action of a schedule.
---@param session Naive.Session
---@param intro string Who sends the prompt and why.
---@param text string
---@param label? string What happened, for the row in the transcript.
---@return integer? seconds Try again after this time. Nothing was sent.
function M.send(session, intro, text, label)
  local id = session.id
  if not naive.sessions.turns(id, { last = 1, items = 0 }) then naive.sessions.load(id) end
  -- Loading takes time. The user may have sent a prompt meanwhile.
  for _, now in ipairs(naive.sessions.list({ writable = true })) do
    if now.id == id and now.busy then return 5 end
  end
  -- Try again later instead of losing a run to a slow provider.
  if not naive.sessions.turns(id, { last = 1, items = 0 }) then return 300 end
  naive.sessions.follow_up(id, intro .. text, {
    origin = { kind = "naive.schedule", data = { first = #intro + 1, label = label } },
  })
end

schedules.register("prompt", {
  -- A prompt needs the turn to be over.
  ready = function(_, session) return not session.busy end,
  describe = function(entry) return entry.args.prompt end,
  run = function(entry, session)
    -- A prompt that waited says what happened.
    local event = entry.event or {}
    local intro = "Naive: scheduled prompt " .. entry.id .. "." .. (event.text and " " .. event.text or "") .. "\n\n"
    return M.send(session, intro, entry.args.prompt, event.label)
  end,
})

naive.on_client(function()
  local ui = require("naive.ui")
  -- Nobody typed this prompt now, so it takes one row, named after what it waited for.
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
end)

---@param ctx Naive.AgentContext
---@param args {prompt: string, every_minutes?: integer, time?: string, days?: integer[], run_at?: string}
---@param wait? Naive.ScheduleWait Instead of a time, as a plugin that watches something describes it.
function M.add(ctx, args, wait)
  assert((args.every_minutes and 1 or 0) + (args.time and 1 or 0) + (args.run_at and 1 or 0) == (wait and 0 or 1),
    wait and "A prompt that waits takes no time" or "Choose every_minutes, time or run_at")
  local at
  if args.run_at then
    local year, month, day, hour, minute = args.run_at:match("^(%d+)-(%d+)-(%d+)[ T](%d+):(%d+)$")
    assert(year, "Expected a local time as YYYY-MM-DD HH:MM")
    at = os.time({ year = tonumber(year), month = tonumber(month), day = tonumber(day),
      hour = tonumber(hour), min = tonumber(minute) })
  end
  local reply = schedules.describe(schedules.add(ctx.session, {
    action = "prompt", args = { prompt = args.prompt },
    every = args.every_minutes, time = args.time, days = args.days, at = at, wait = wait,
  }))
  reply.next = wait and "Naive sends you the prompt in a new message once that happens. Do not poll." or nil
  return reply
end

---Everything that the calling session has scheduled, also by other plugins.
---@param ctx Naive.AgentContext
function M.show(ctx)
  local rows = naive.json.decode("[]")
  for _, session in ipairs(naive.sessions.list()) do
    if session.id == ctx.session then
      for _, entry in ipairs(schedules.list(session)) do rows[#rows + 1] = schedules.describe(entry) end
    end
  end
  return { schedules = rows, now = os.date("%Y-%m-%d %H:%M, %A") }
end

---@param ctx Naive.AgentContext
---@param args {schedule_id: string}
function M.cancel(ctx, args)
  assert(schedules.cancel(ctx.session, args.schedule_id), "Unknown schedule in this session")
  return { schedule_id = args.schedule_id, cancelled = true }
end

return M
