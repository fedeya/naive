-- Stage a callback's requests until it returns successfully.
local pending, displayed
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
  assert(opts.split == nil or opts.split == "right" or opts.split == "down", "expected right or down")
  request("open", { path = path, argv = opts.command or {}, split = opts.split })
end

naive.windows = {}
function naive.windows.split(direction)
  assert(direction == "right" or direction == "down", "expected right or down")
  request("window", { action = direction })
end
function naive.windows.resize(amount)
  assert(math.type(amount) == "integer" and math.abs(amount) <= 100,
    "expected an integer percentage from -100 to 100")
  request("window", { action = "resize", amount = amount })
end
for _, action in ipairs({ "close", "swap", "zoom", "previous_turn", "next_turn", "select_turn" }) do
  naive.windows[action] = function() request("window", { action = action }) end
end

naive.requests = {}
function naive.requests.list()
  assert(pending, "call this function from an action callback")
  return displayed or {}
end

function naive.requests.respond(item, action)
  assert(type(item) == "table" and item.handle, "expected a request")
  assert(type(action) == "string", "expected an action ID")
  request("response", { handle = item.handle, action = action })
end

function naive.requests.decline()
  local item = naive.requests.list()[1]
  if not item or item.responding then return end
  for _, action in ipairs(item.actions) do
    if action.id == "decline" then return naive.requests.respond(item, action.id) end
  end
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

return function(callback, requests, ...)
  pending, displayed = {}, requests
  local ok, err = pcall(callback, ...)
  local result = pending
  pending, displayed = nil, nil
  if not ok then error(err, 0) end
  return result
end
