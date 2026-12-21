-- Stage a callback's requests until it returns successfully.
---@class Naive.Pending
---@field picker? Naive.Picker
---@field discover? fun(items: Naive.Project[])
---@field open? {path: string, argv?: string[], split?: Naive.Split, create?: boolean}
---@field window? {action: string, amount?: integer}
---@field response? {handle: Naive.RequestHandle, action: string}
---@field options? {id: string, value: string}[]
---@field draft? {id: integer, text?: string, submit?: boolean}
---@field focus? integer
---@field notice? string
---@type Naive.Pending?, Naive.Request[]?
local pending, displayed
---@param key "picker"|"discover"|"open"|"window"|"response"|"draft"|"focus"|"notice"
---@param value table|function|integer|string
local function request(key, value)
  assert(pending, "call this function from an action callback")
  assert(not pending[key], "duplicate request: " .. key)
  pending[key] = value
end

naive.ui.select = require("naive.ui.select")
---@param spec Naive.Picker
function naive.ui.picker(spec)
  assert(type(spec.rows) == "function" and type(spec.choose) == "function")
  request("picker", spec)
end

---@param done fun(items: Naive.Project[])
function naive.projects.list(done)
  assert(type(done) == "function", "expected a callback")
  request("discover", done)
end
---@param path string
function naive.projects.open(path)
  request("open", { path = path })
end

---@param opts? Naive.TerminalOptions
function naive.terminals.open(opts)
  opts = opts or {}
  local path = opts.cwd or naive.projects.current() or "."
  assert(opts.split == nil or opts.split == "right" or opts.split == "down", "expected right or down")
  request("open", { path = path, argv = opts.command or {}, split = opts.split })
end

---@param direction Naive.Split
function naive.windows.split(direction)
  assert(direction == "right" or direction == "down", "expected right or down")
  request("window", { action = direction })
end
---@param amount integer
function naive.windows.resize(amount)
  assert(math.type(amount) == "integer" and math.abs(amount) <= 100,
    "expected an integer percentage from -100 to 100")
  request("window", { action = "resize", amount = amount })
end
for _, action in ipairs({ "close", "swap", "zoom", "previous_turn", "next_turn", "select_turn" }) do
  naive.windows[action] = function() request("window", { action = action }) end
end

---@return Naive.Request[]
function naive.requests.list()
  assert(pending, "call this function from an action callback")
  return displayed or {}
end

---@param item Naive.Request
---@param action string
function naive.requests.respond(item, action)
  assert(type(item) == "table" and item.handle, "expected a request")
  assert(type(action) == "string", "expected an action ID")
  request("response", { handle = item.handle, action = action })
end

---@param id string
local function answer_first(id)
  local item = naive.requests.list()[1]
  if not item or item.responding then return end
  for _, action in ipairs(item.actions) do
    if action.id == id then return naive.requests.respond(item, id) end
  end
end

function naive.requests.approve() answer_first("approve") end
function naive.requests.decline() answer_first("decline") end

---@param id Naive.SessionId
---@return Naive.SessionId
local function session_id(id)
  assert(math.type(id) == "integer" and id > 0, "expected a positive session ID")
  return id
end

---@param id Naive.SessionId
function naive.sessions.submit(id)
  request("draft", { id = session_id(id), submit = true })
end

---@param id Naive.SessionId
---@param text string
function naive.sessions.set_draft(id, text)
  assert(type(text) == "string", "expected draft text")
  request("draft", { id = session_id(id), text = text })
end

---@param id string
---@param value string
function naive.sessions.set_option(id, value)
  assert(type(id) == "string" and type(value) == "string", "expected an option and a value")
  assert(pending, "call this function from an action callback")
  pending.options = pending.options or {}
  table.insert(pending.options, { id = id, value = value })
end

---@param id Naive.SessionId
function naive.sessions.focus(id)
  request("focus", session_id(id))
end
---@param opts {cwd: string}
function naive.sessions.create(opts)
  request("open", { path = opts.cwd, create = true })
end

---@param message string
function naive.notify(message)
  request("notice", tostring(message))
end

---@param callback function
---@param requests Naive.Request[]?
---@param ... unknown
---@return Naive.Pending
return function(callback, requests, ...)
  pending, displayed = {}, requests
  local ok, err = pcall(callback, ...)
  local result = pending
  pending, displayed = nil, nil
  if not ok then error(err, 0) end
  return result
end
