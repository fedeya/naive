-- Stage a callback's requests until it returns successfully.
---@class Naive.Pending
---@field float? Naive.Float
---@field close? boolean
---@field processes? table[]
---@field discover? fun(paths: string[])
---@field open? {path: string, argv?: string[], split?: Naive.Split, create?: boolean}
---@field window? {action: string, amount?: integer}
---@field response? {handle: Naive.RequestHandle, action: string}
---@field options? {id: string, value: string}[]
---@field draft? {id: integer, text?: string, submit?: boolean}
---@field focus? integer
---@field notice? string
-- What the host lends to a callback.
---@class Naive.Lent
---@field requests? Naive.Request[]
---@field float? Naive.Float
---@field sessions fun(): Naive.Session[]
---@type Naive.Pending?, Naive.Lent?
local pending, lent
---@param key "float"|"close"|"discover"|"open"|"window"|"response"|"draft"|"focus"|"notice"
---@param value table|function|integer|string|boolean
local function request(key, value)
  assert(pending, "call this function from an action callback")
  assert(not pending[key], "duplicate request: " .. key)
  pending[key] = value
end

naive.ui.select = require("naive.ui.select")
---@param spec Naive.Float
function naive.ui.float(spec)
  assert(type(spec) == "table" and type(spec.render) == "function", "ui.float needs a render function")
  request("float", spec)
end
function naive.ui.close()
  assert(pending, "call this function from an action callback")
  pending.close = true
end
---@param spec Naive.Float
---@return boolean
function naive.ui.is_open(spec)
  assert(pending and lent, "call this function from an action callback")
  if pending.float then return pending.float == spec end
  return not pending.close and lent.float == spec
end

---@param spec table
local function process(spec)
  assert(pending, "call this function from an action callback")
  pending.processes = pending.processes or {}
  table.insert(pending.processes, spec)
end

local Process = {}
Process.__index = Process
---@param self Naive.Process
function Process.kill(self) process({ id = self.id, kill = true }) end

local processes = 0
---@param command string[]
---@param opts? Naive.ProcessOptions
---@param on_exit? fun(result: Naive.ProcessResult)
---@return Naive.Process
function naive.system(command, opts, on_exit)
  assert(type(command) == "table" and type(command[1]) == "string" and command[1] ~= "",
    "expected a program followed by its arguments")
  opts = opts or {}
  processes = processes + 1
  process({
    id = processes, command = command, cwd = opts.cwd or naive.projects.current(),
    env = opts.env, stdin = opts.stdin, timeout = opts.timeout,
    on_stdout = opts.on_stdout, on_stderr = opts.on_stderr,
    on_exit = on_exit or function(result)
      if result.error then naive.notify(result.error) end
    end,
  })
  return setmetatable({ id = processes }, Process)
end

naive.projects.list = require("naive.projects").list
---@param done fun(paths: string[])
function naive.projects.scan(done)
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
  return lent and lent.requests or {}
end

---@return Naive.Session[]
function naive.sessions.list()
  assert(lent, "call this function from an action callback")
  return lent.sessions()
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
---@param host Naive.Lent
---@param ... unknown
---@return Naive.Pending
return function(callback, host, ...)
  pending, lent = {}, host
  local ok, err = pcall(callback, ...)
  local result = pending
  pending, lent = nil, nil
  if not ok then error(err, 0) end
  return result
end
