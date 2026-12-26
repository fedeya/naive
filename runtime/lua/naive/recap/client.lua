local ui = require("naive.ui")
local group = naive.group("recap", { clear = true, role = "client" })
local R = {}

local notes = {}
local attached, focused = false, false

local function clear(id)
  local note = notes[id]
  if not note then
    return
  end
  notes[id] = nil
  if note.shown then
    ui.redraw()
  end
  for _, stop in ipairs(note.listeners) do
    stop()
  end
end

local function away(note)
  return not focused or not naive.resources.visible(note.resource)
end

local function generate(note)
  local id = note.id
  if notes[id] ~= note then
    return
  end
  if not note.manual and (not attached or not away(note) or naive.g.recap == false) then
    note.started = false
    return
  end
  local recap, reason = naive.bridge.call("recap.generate", { session = note.uuid, agent = note.agent })
  -- A prompt or a provider switch can invalidate a suspended request.
  if notes[id] ~= note then
    return
  end
  if not recap or not recap.text then
    if note.manual and not (recap and recap.stale) then
      naive.notify(reason or "No recap available")
    end
    return clear(id)
  end
  note.text = recap.text
  note.shown = note.manual or not away(note)
  if note.shown then
    ui.redraw()
  end
end

-- A focus change may trigger several independent, suspendable requests.
local function request(note)
  if note.started then
    return
  end
  note.started = true
  naive.defer(0, function()
    generate(note)
  end)
end

local function update(note)
  if notes[note.id] ~= note then
    return
  end
  if not note.manual and naive.g.recap == false then
    return clear(note.id)
  end
  if not away(note) then
    if note.text and not note.shown then
      note.shown = true
      ui.redraw()
    end
  elseif note.shown then
    clear(note.id)
  elseif attached and note.ready then
    request(note)
  end
end

local function track(session)
  local id, resource = session.id, session.conversation
  local note = { id = id, uuid = session.uuid, resource = resource, agent = session.conversation_provider }
  notes[id] = note
  local function changed()
    update(note)
  end
  note.listeners = {
    resource:on("visible", changed),
    resource:on("hidden", changed),
    resource:on("dispose", function()
      clear(id)
    end),
  }
  return note
end

group:on("workspace.focus", function(event)
  attached, focused = event.attached, event.focused
  for _, note in pairs(notes) do
    update(note)
  end
end)

local function reset(event)
  clear(event.session.id)
end
group:on("session.before_submit", reset)
group:on("session.start", reset)
group:on("session.backend_changed", reset)
group:on("session.finish", function(event)
  local session = event.session
  clear(session.id)
  -- Ignore background sessions the user has never opened.
  if event.outcome ~= "completed" or naive.g.recap == false or session.visited == 0 then
    return
  end
  if not naive.agent.providers[session.conversation_provider] then
    return
  end
  local latest = naive.sessions.turns(session.id, { last = 1, items = 0 })
  if not latest or not latest[1] or latest[1].index < 3 then
    return
  end
  local note = track(session)
  naive.defer(180000, function()
    note.ready = true
    update(note)
  end)
end, { desc = "Prepare a recap while the conversation is out of sight" })

function R.command()
  for _, session in ipairs(naive.sessions.list()) do
    if session.active then
      if session.busy then
        return naive.notify("Wait for this turn to finish")
      end
      if not naive.agent.providers[session.conversation_provider] then
        return naive.notify("No recap agent for this session")
      end
      local note = notes[session.id] or track(session)
      note.manual = true
      if note.text then
        note.shown = true
        return
      end
      return request(note)
    end
  end
end

---@param ctx Naive.ConversationContext
function R.render(ctx)
  local note = notes[ctx.session.id]
  if not note or not ctx.owns_draft or ctx.height < 5 or ctx.width < 15 then
    return
  end
  local text = note.shown and note.text or note.manual and "Summarizing…"
  if not text then
    return
  end
  local width, lines = ctx.width - 10, {}
  if ctx.height >= 10 then
    lines[1] = {}
  end
  local label = ui.span("  Recap  ", "accent", true)
  while text ~= "" do
    local line = naive.str.truncate(text, width)
    if line == text or #lines + 1 >= ctx.height // 4 then
      lines[#lines + 1] = { label, ui.span(line) }
      break
    end
    -- Keep words intact where possible, including after a wide character.
    local prefix = line:gsub("…$", "")
    local part = prefix:match("^(.+) ") or prefix
    lines[#lines + 1] = { label, ui.span(part) }
    text = text:sub(#part + 1):gsub("^ +", "")
    label = ui.span("         ")
  end
  return ui.text(lines, { height = #lines })
end

require("naive.components.conversation"):before("composer", "recap", R.render)

return R
