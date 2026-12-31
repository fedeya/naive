return function(lent)
local state = naive.state
local M = {
  attached = state.atom(naive.role ~= "daemon"),
  focused = state.atom(false),
  active_session = state.atom(nil),
  started = state.atom(false),
  daemon_ready = state.atom(false),
  storage_ready = state.atom(false),
}

local sessions = setmetatable({}, { __mode = "v" })
local function key(session)
  local host = session.host or ""
  return session.id .. ":" .. #host .. ":" .. host .. (session.uuid or "")
end

local function summary(s, revision)
  return {
    id = s.id,
    uuid = s.uuid,
    host = s.host,
    cwd = s.cwd,
    ready = s.ready,
    provider = s.provider,
    conversation_provider = s.conversation_provider,
    status = s.status,
    busy = s.busy,
    background = s.background,
    visited = s.visited,
    revision = revision,
  }
end

function naive.sessions.state(session)
  local id = key(session)
  local item = sessions[id]
  if not item then
    item = state.atom(summary(session, 0), { equals = state.shallow_equal })
    sessions[id] = item
  end
  return item
end

local function update(name, event)
  local s = event.session
  local item = sessions[key(s)]
  if name == "enter" then
    M.active_session:set(s.id)
  end
  if not item then
    return
  end
  local revision = item:get().revision
  if name == "before_submit" or name == "start" or name == "backend_changed" or name == "finish" then
    revision = revision + 1
  end
  local value = summary(s, revision)
  if name == "directory" then
    value.cwd = event.cwd
  end
  item:set(value)
end

local scope = naive.scope("session_state", { clear = true })
local events = naive.sessions.events
local function track(stream, name)
  scope:on(stream, function(event)
    update(name, event)
  end)
end
track(events.synced, "synced")
track(events.directory_requested, "directory")
track(events.moved, "moved")
track(events.started, "start")
track(events.finished, "finish")
track(events.request, "request")
scope:hook(naive.sessions.before_submit, function(event)
  update("before_submit", event)
end)

local pending
scope:defer(function() if pending then naive.cancel_timer(pending.publish) end end)
local function present(id)
  if pending and pending.id == id then
    return
  end
  if pending then
    naive.cancel_timer(pending.publish)
  end
  pending = nil
  if M.active_session:get() == id then
    return
  end
  local function publish()
    pending = nil
    M.active_session:set(id)
  end
  pending = { id = id, publish = publish }
  naive.defer(0, publish, true)
end

lent.workspace = {
  update = update,
  present = present,
}

return M
end
