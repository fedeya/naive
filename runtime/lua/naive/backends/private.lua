-- Providers can repeat their configuration in an error. Hide the values that
-- Naive gave them before a person or another agent reads it. Each provider has
-- its own Lua state, so this list only holds what that provider received.
local worker = naive --[[@as Naive.Worker]]
local M = {}

-- Hiding something as short as a port or a flag would garble any message, and
-- nothing this short is a credential.
local SHORTEST = 4
---@type {size: integer, pattern: string}[], table<string, true>
local values, known = {}, {}

---@param value string
local function add(value)
  value = value:match("^%s*(.-)%s*$")
  if #value < SHORTEST or known[value] then return end
  known[value] = true
  values[#values + 1] = { size = #value, pattern = (value:gsub("%p", "%%%0")) }
  -- A message that quotes JSON has it with escapes.
  add(worker.json.encode(value):sub(2, -2))
end

---Remember the private values of an integration. Earlier ones stay, since a
---process can outlive the configuration it started with.
---@param integration? Naive.AgentIntegration
function M.learn(integration)
  if not integration then return end
  local count = #values
  for _, value in pairs(integration.server and integration.server.env or {}) do add(value) end
  for _, spec in pairs(integration.servers or {}) do
    for _, value in pairs(spec.env or {}) do add(value) end
    for _, value in pairs(spec.headers or {}) do
      add(value)
      -- A message can name the credential without its scheme, such as Bearer.
      add(value:match("^%s*%S+%s+(.*)$") or "")
    end
  end
  -- A value can be part of a longer one, which has to go first.
  if #values > count then table.sort(values, function(a, b) return a.size > b.size end) end
end

---@generic T
---@param text T An error as the provider sent it. Anything but text stays as it is.
---@return T
function M.hide(text)
  if type(text) ~= "string" then return text end
  for _, value in ipairs(values) do text = text:gsub(value.pattern, "[private]") end
  return text
end

return M
