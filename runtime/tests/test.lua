-- Each spec registers its cases before the host supplies a fresh app to one of them.
local M = { cases = {} }
local prefix = ""

---@class TestApp
---@field open fun(self: TestApp, path: string)
---@field restore fun(self: TestApp, sessions: {parent?: integer, updated_at?: integer, stage?: string}[])
---@field current fun(self: TestApp): Naive.Session?
---@field feed fun(self: TestApp, keys: string)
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

function M.eq(expected, actual)
  local diff = mismatch(expected, actual, "value")
  if diff then error(diff, 2) end
end

return M
