local state = naive.state
local M = {
  attached = state.atom(naive.role ~= "daemon"),
  focused = state.atom(false),
  active_session = state.atom(nil),
}

naive.on("workspace.focus", function(event)
  state.batch(function()
    M.attached:set(event.attached)
    M.focused:set(event.focused)
  end)
end)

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

local group = naive.group("session_state")
for _, name in ipairs {
  "enter",
  "synced",
  "directory",
  "moved",
  "before_submit",
  "start",
  "backend_changed",
  "finish",
  "request",
  "background",
} do
  group:on("session." .. name, function(event)
    update(name, event)
  end)
end

return M
