-- Stage a callback's requests until it returns successfully.
local pending
local function request(key, value)
  assert(pending, "call this function from an action callback")
  assert(not pending[key], "duplicate request: " .. key)
  pending[key] = value
end

naive.ui.select = require("naive.ui.select")
function naive.ui.picker(spec)
  assert(type(spec.rows) == "function" and type(spec.choose) == "function")
  request("picker", spec)
end

naive.projects = {}
function naive.projects.list(done)
  assert(type(done) == "function", "expected a callback")
  request("discover", done)
end
function naive.projects.open(path)
  request("open", { path = path })
end

function naive.terminals.open(opts)
  opts = opts or {}
  local path = opts.cwd or naive.projects.current() or "."
  request("open", { path = path, argv = opts.command or {} })
end

naive.sessions = {}
local function session_id(id)
  assert(math.type(id) == "integer" and id > 0, "expected a positive session ID")
  return id
end

function naive.sessions.submit(id)
  request("draft", { id = session_id(id), submit = true })
end

function naive.sessions.set_draft(id, text)
  assert(type(text) == "string", "expected draft text")
  request("draft", { id = session_id(id), text = text })
end

function naive.sessions.focus(id)
  request("focus", session_id(id))
end
function naive.sessions.create(opts)
  request("open", { path = opts.cwd, create = true })
end

function naive.notify(message)
  request("notice", tostring(message))
end

return function(callback, ...)
  pending = {}
  local ok, err = pcall(callback, ...)
  local result = pending
  pending = nil
  if not ok then error(err, 0) end
  return result
end
