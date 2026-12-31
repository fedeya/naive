local M = { cases = {} }
local prefix = ""

---@class TestBounds
---@field width integer
---@field height integer
---@field x integer
---@field y integer

---@class TestDialog: TestBounds
---@field text string
---@field title string
---@field rows string[]
---@field highlights string[][]
---@field selected? integer
---@field preview? string[]
---@field preview_x? integer
---@field preview_y? integer

---@class TestPane
---@field key? string
---@field rows? {item: string, text: string}[] What a document shows, with its decorations.
---@field spans? {text: string, style: string, clickable: boolean}[]
---@field bounds TestBounds
---@field focused boolean
---@field prompt boolean
---@field transcript boolean
---@field lines? string[]
---@field vim? boolean
---@field margin_top? integer
---@field completions? string[] Full draft replacements in menu order.

---@class TestApp
---@field workers fun(self: TestApp) Run worker completions until no tasks are waiting on workers.
---@field timers fun(self: TestApp) Run one due timer.
---@field click_span fun(self: TestApp, key: string, index: integer)
---@field exit_terminal fun(self: TestApp, id: integer)
---@field open fun(self: TestApp, path: string)
---@field terminal_tab fun(self: TestApp) Add a terminal tab without launching a process.
---@field window_terminal fun(self: TestApp, key: string): integer?
---@field restore fun(self: TestApp, sessions: {parent?: integer, updated_at?: integer, stage?: string, title?: string}[])
---@field mount fun(self: TestApp, host: string, sessions?: {cwd: string, title?: string}[]): integer[] Simulate another computer with these sessions and return their IDs.
---@field current fun(self: TestApp): Naive.Session?
---@field feed fun(self: TestApp, keys: string): "quit"?
---@field notice fun(self: TestApp): string?
---@field dialog fun(self: TestApp, width?: integer, height?: integer): TestDialog?
---@field filter fun(self: TestApp, text: string, mode?: "n"|"i")
---@field click fun(self: TestApp, row: integer)
---@field close fun(self: TestApp)
---@field key_preview fun(self: TestApp, prefix: string, global?: boolean, width?: integer, height?: integer): {title: string, text: string}?
---@field turn fun(self: TestApp, prompt: string, reply: string) Add a synthetic completed turn.
---@field draft fun(self: TestApp, text: string)
---@field submit fun(self: TestApp): "quit"? Invoke the composer without starting a worker.
---@field panes fun(self: TestApp, width: integer, height: integer): TestPane[]
---@field select fun(self: TestApp, key: string, id: integer|string)
---@field focused fun(self: TestApp): string?
---@field list_ids fun(self: TestApp, key: string): (integer|string)[]

---@param name string
---@param body fun()
function M.describe(name, body)
  local previous = prefix
  prefix = prefix .. name .. " / "
  body()
  prefix = previous
end

---@param name string
---@param body fun(app: TestApp)
function M.it(name, body)
  local key = prefix .. name
  assert(type(body) == "function", "expected a test function")
  assert(not M.cases[key], "duplicate test: " .. key)
  M.cases[key] = body
end

---@param app TestApp
---@return {number: integer, name: string, terminal?: integer}
function M.tab(app)
  local session = app:current()
  for number, tab in ipairs(naive.tabs.list(session and session.id or 0)) do
    if tab.active then
      local terminal = tab.key and assert(app:window_terminal(tab.key))
      return { number = number, name = tab.name, terminal = terminal }
    end
  end
  error("missing active tab")
end

local function display(value)
  if type(value) == "string" then return ("%q"):format(value) end
  return tostring(value)
end

---Compare scalars and plain tables, reporting the first differing field.
local function mismatch(expected, actual, path)
  if expected == actual then return end
  if type(expected) ~= "table" or type(actual) ~= "table" then
    return ("%s: expected %s, got %s"):format(path, display(expected), display(actual))
  end
  for key, value in pairs(expected) do
    local diff = mismatch(value, actual[key], path .. "[" .. tostring(key) .. "]")
    if diff then return diff end
  end
  for key in pairs(actual) do
    if expected[key] == nil then return path .. ": unexpected key " .. tostring(key) end
  end
end

---The sessions that a list shows, without its headings.
---@param app TestApp
---@param key? string
---@return integer[]
function M.sessions(app, key)
  local ids = {}
  local lines = app:list_ids(key or "sessions")
  local i = 1
  while i <= #lines do
    local id = lines[i]
    if type(id) == "number" then
      M.eq(id, lines[i + 1])
      ids[#ids + 1] = id
      i = i + 1
    end
    i = i + 1
  end
  return ids
end

---Put every session in one project, so that the sidebar lists them all.
function M.one_project()
  require("naive.sessions").group = function() return "work", "work" end
end

function M.eq(expected, actual)
  local diff = mismatch(expected, actual, "value")
  if diff then error(diff, 2) end
end

function M.stub(target, replacements)
  local previous = {}
  for key, value in pairs(replacements) do
    previous[key] = assert(target[key], "unknown stub target: " .. key)
    target[key] = value
  end
  return setmetatable({}, { __close = function()
    for key, value in pairs(previous) do target[key] = value end
  end })
end

function M.session_list(sessions)
  return function(opts)
    if not opts then return sessions end
    local matched = {}
    for _, session in ipairs(sessions) do
      if (not opts.id or session.id == opts.id) and (not opts.active or session.active)
          and (not opts.uuid or session.uuid == opts.uuid) then
        matched[#matched + 1] = session
      end
    end
    return matched
  end
end

return M
