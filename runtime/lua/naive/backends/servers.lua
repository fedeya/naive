-- Visit the MCP servers of an integration in name order, so that each
-- adapter sends the same configuration for the same input.
---@param values? table<string, any>
---@return fun(): string?, any
return function(values)
  local names = {}
  for name in pairs(values or {}) do names[#names + 1] = name end
  table.sort(names)
  local i = 0
  return function()
    i = i + 1
    if names[i] then return names[i], values[names[i]] end
  end
end
