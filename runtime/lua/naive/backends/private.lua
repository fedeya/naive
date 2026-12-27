local worker = naive --[[@as Naive.Worker]]
local M = {}

local SHORTEST = 8
local WORD = "%w_\128-\255"
---@type {size: integer, pattern: string}[], table<string, true>
local values, known = {}, {}

---@param text string
---@param pattern string
local function register(text, pattern)
  if known[text] then
    return
  end
  known[text] = true
  values[#values + 1] = { size = #text, pattern = pattern }
end

---@param text string
local function literal(text)
  local pattern = text:gsub("%p", "%%%0")
  if text:find("^[" .. WORD .. "]+$") then
    pattern = "%f[" .. WORD .. "]" .. pattern .. "%f[^" .. WORD .. "]"
  end
  register(text, pattern)
end

---Register a value once in each form that a message commonly has it.
---@param value string
local function add(value)
  value = value:match("^%s*(.-)%s*$")
  if #value < SHORTEST then
    return
  end
  literal(value)
  literal(worker.json.encode(value):sub(2, -2))
  local encoded, pattern = {}, {}
  for char in value:gmatch(".") do
    local plain = char:find("[%w_.~-]") ~= nil
    encoded[#encoded + 1] = plain and char or ("%%%02X"):format(char:byte())
    pattern[#pattern + 1] = plain and char:gsub("%p", "%%%0")
      or "%%"
        .. ("%02X"):format(char:byte()):gsub("%a", function(digit)
          return "[" .. digit .. digit:lower() .. "]"
        end)
  end
  if table.concat(encoded) ~= value then
    register(table.concat(encoded), table.concat(pattern))
  end
end

---Remember the private values of an integration. Earlier ones stay, since a
---process can outlive the configuration it started with.
---@param integration? Naive.AgentIntegration
function M.learn(integration)
  if not integration then
    return
  end
  local count = #values
  for _, value in pairs(integration.server and integration.server.env or {}) do
    add(value)
  end
  for _, spec in pairs(integration.servers or {}) do
    for _, value in pairs(spec.env or {}) do
      add(value)
    end
    for _, value in pairs(spec.headers or {}) do
      add(value)
      add(value:match("^%s*%S+%s+(.*)$") or "")
    end
  end
  if #values > count then
    table.sort(values, function(a, b)
      return a.size > b.size
    end)
  end
end

---@generic T
---@param text T An error as the provider sent it. Anything but text stays as it is.
---@return T
function M.hide(text)
  if type(text) ~= "string" then
    return text
  end
  for _, value in ipairs(values) do
    text = text:gsub(value.pattern, "[private]")
  end
  return text
end

return M
