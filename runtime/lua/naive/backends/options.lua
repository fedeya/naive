local M = {}

M.levels = { plan = 1, ["read-only"] = 1, workspace = 2, auto = 3, full = 4 }

local labels = {
  ["read-only"] = "Read only",
  default = "Agent rules",
  workspace = "Edit project",
  plan = "Plan",
  auto = "Auto",
  full = "Full access",
}

---@return Naive.OptionSpec
function M.permissions(entries, default, strict)
  local choices = {}
  for i, entry in ipairs(entries) do
    choices[i] = { id = entry.id, label = entry.label or labels[entry.id], detail = entry.detail }
  end
  return { id = "permissions", name = "Permissions", default = default, strict = strict, choices = choices }
end

function M.index(entries)
  local by_id = {}
  for _, entry in ipairs(entries) do
    by_id[entry.id] = entry
  end
  return by_id
end

function M.problem(permissions, level, message)
  if level and not permissions[level] then
    return message .. level
  end
end

---@param value unknown
---@return string?
function M.str(value)
  return type(value) == "string" and value ~= "" and value or nil
end

---@param choices Naive.OptionChoice[]
---@param id unknown
---@return boolean
function M.has_choice(choices, id)
  if type(id) ~= "string" then
    return false
  end
  for _, choice in ipairs(choices) do
    if choice.id == id then
      return true
    end
  end
  return false
end

---@return Naive.OptionSpec
function M.spec(id, choices, default, name)
  return { id = id, name = name or (id == "model" and "Model" or "Reasoning"), default = default, choices = choices }
end

---@return Naive.OptionSpec[]?
function M.reasoning(choices, configured, fallback)
  if #choices == 0 then
    return nil
  end
  return { M.spec("reasoning", choices, M.has_choice(choices, configured) and configured or fallback) }
end

---@return Naive.OptionSpec[]
function M.models(models, default, permission)
  if #models == 0 then
    return { permission }
  end
  return { M.spec("model", models, default), permission }
end

return M
