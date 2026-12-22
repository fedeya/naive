---Named instructions are evaluated in registration order for a session.
---@class Naive.Instructions
local M = {}
local entries = {}

---@param name string
---@param source string|fun(ctx: Naive.AgentContext): string?
function M.add(name, source)
  assert(type(name) == "string" and name ~= "", "expected an instruction name")
  assert(type(source) == "string" or type(source) == "function", "expected text or a callback")
  for _, entry in ipairs(entries) do
    if entry.name == name then
      entry.source = source
      return
    end
  end
  entries[#entries + 1] = { name = name, source = source }
end

function M.remove(name)
  for i, entry in ipairs(entries) do
    if entry.name == name then return table.remove(entries, i) end
  end
end

function M.clear() entries = {} end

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
