local ui = require("naive.ui")
local group
local workspace, state = naive.workspace, naive.state
local R, notes = {}, {}
local displays = state.atom {}

local function display(id, text)
  displays:update(function(before)
    if before[id] == text then
      return before
    end
    local after = {}
    for key, value in pairs(before) do
      after[key] = value
    end
    after[id] = text
    return after
  end)
end

local function track(session, requested)
  local id, resource = session.id, session.conversation
  if notes[id] then
    notes[id].scope:close()
  end
  local scope = naive.resources.scope(resource):child()
  local remove = group and group:defer(function()
    scope:close()
  end)
  local live = naive.sessions.state(session)
  local visible = naive.resources.visibility(resource)
  local note =
    { scope = scope, manual = state.atom(requested == true), ready = state.atom(false), text = state.atom(nil) }
  notes[id] = note
  scope:defer(function()
    if remove then
      remove()
    end
    if notes[id] == note then
      notes[id] = nil
      display(id, nil)
    end
  end)
  scope:watch(function()
    return live:get().revision
  end, function()
    scope:close()
  end)

  local away = state.computed(function()
    return not workspace.focused:get() or not visible:get()
  end)
  local function generate()
    naive.sleep(0)
    if not note.manual:get() and (not workspace.attached:get() or not away:get() or naive.g.recap == false) then
      note.started = false
      return
    end
    local s = live:get()
    local recap, reason = naive.bridge.call("recap.generate", {
      session = s.uuid,
      agent = s.conversation_provider,
    }, nil, { host = s.host })
    if recap and recap.text then
      return note.text:set(recap.text)
    end
    if note.manual:get() and not (recap and recap.stale) then
      naive.notify(reason or "No recap available")
    end
    scope:close()
  end

  scope:effect(function()
    local manual, text, hidden = note.manual:get(), note.text:get(), away:get()
    if not manual and naive.g.recap == false then
      return scope:close()
    end
    if hidden and note.shown then
      return scope:close()
    end
    if text and (manual or not hidden) then
      note.shown = true
      display(id, text)
    elseif not text and (manual or note.ready:get() and workspace.attached:get() and hidden) then
      if manual then
        display(id, "Summarizing…")
      end
      if not note.started then
        note.started = true
        scope:spawn(generate)
      end
    end
  end)
  return note, scope
end

local function finished(event)
  local session = event.session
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
  local note, scope = track(session)
  scope:spawn(function()
    naive.sleep(180000)
    note.ready:set(true)
  end)
end

function R.command()
  local session = naive.sessions.list({ active = true })[1]
  if not session then
    return
  end
  if session.busy then
    return naive.notify("Wait for this turn to finish")
  end
  if not naive.agent.providers[session.conversation_provider] then
    return naive.notify("No recap agent for this session")
  end
  local note = notes[session.id] or track(session, true)
  note.manual:set(true)
end

---@param ctx Naive.ConversationContext
function R.render(ctx)
  if not ctx.owns_draft or ctx.height < 5 or ctx.width < 15 then
    return
  end
  local text = displays:get()[ctx.session.id]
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
    local prefix = line:gsub("…$", "")
    local part = prefix:match("^(.+) ") or prefix
    lines[#lines + 1] = { label, ui.span(part) }
    text = text:sub(#part + 1):gsub("^ +", "")
    label = ui.span("         ")
  end
  return ui.text(lines, { height = #lines })
end

function R.is_enabled()
  return group ~= nil and not group.closed
end

function R.setup()
  group = naive.scope("recap", { clear = true, role = "client" })
  group:on(
    naive.sessions.events.finished,
    finished,
    { desc = "Prepare a recap while the conversation is out of sight" }
  )
  group:defer(naive.commands.add("recap", R.command, "Summarize this conversation"))
  local parts = require("naive.components.conversation")
  parts:before("composer", "recap", R.render)
  group:defer(function()
    parts:remove("recap")
  end)
end

return R
