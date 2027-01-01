return function(lent)
---Named instructions are evaluated in registration order for a session.
---@class Naive.Instructions
local M = {}
local entries = {}

---@param name string
---@param source string|fun(ctx: Naive.AgentContext): string?
function M.add(name, source)
  assert(type(name) == "string" and name ~= "", "expected an instruction name")
  assert(type(source) == "string" or type(source) == "function", "expected text or a callback")
  local startup = lent.startup
  local automatic = startup and startup.user_counts
  if automatic and (startup.instructions_cleared or startup.instructions[name]) then return end
  for _, entry in ipairs(entries) do
    if entry.name == name then
      if automatic then return end
      entry.source = source
      return
    end
  end
  lent.append(entries, { name = name, source = source })
end

function M.remove(name)
  if lent.startup then lent.startup.instructions[name] = true end
  for i, entry in ipairs(entries) do
    if entry.name == name then return table.remove(entries, i) end
  end
end

function M.clear()
  if lent.startup then lent.startup.instructions_cleared = true end
  entries = {}
end

function M.list()
  local names = {}
  for i, entry in ipairs(entries) do names[i] = entry.name end
  return names
end

function M.resolve(ctx)
  local parts = {}
  for _, entry in ipairs(entries) do
    local text = entry.source
    if type(text) == "function" then text = text(ctx) end
    assert(text == nil or type(text) == "string", "expected instruction text from " .. entry.name)
    if text and text:find("%S") then parts[#parts + 1] = text end
  end
  if #parts > 0 then return table.concat(parts, "\n\n") end
end

return M
end
