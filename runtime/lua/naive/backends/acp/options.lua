local M = {}

---@param agent table
---@return Naive.OptionSpec
function M.permission_spec(agent)
  if agent.permissions then
    local choices = {}
    for _, entry in ipairs(agent.permissions) do
      choices[#choices + 1] = { id = entry.id, label = entry.label, detail = entry.detail }
    end
    return { id = "permissions", name = "Permissions", default = "default", strict = true, choices = choices }
  end
  return {
    id = "permissions",
    name = "Permissions",
    default = "default",
    strict = true,
    choices = {
      { id = "default", label = "Agent rules", detail = "Show approval requests from " .. agent.name },
      { id = "full", label = "Full access", detail = agent.full_detail },
    },
  }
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

---@param option table
---@param with_current boolean
---@return Naive.OptionChoice[]
function M.choices(option, with_current)
  local choices = {}
  if with_current then
    choices[1] = { id = "current", label = "Current " .. option.name:lower() }
  end
  for _, entry in ipairs(type(option.options) == "table" and option.options or {}) do
    for _, value in ipairs(entry.options or { entry }) do
      if type(value.value) == "string" then
        choices[#choices + 1] = { id = value.value, label = value.name, detail = value.description }
      end
    end
  end
  return choices
end

---@param catalog table<string, Naive.OptionSpec>
---@param agent table
---@return Naive.OptionSpec[]
function M.catalog_specs(catalog, agent)
  local specs = {}
  for _, id in ipairs { "model", "reasoning", "mode" } do
    if catalog[id] then
      specs[#specs + 1] = catalog[id]
    end
  end
  specs[#specs + 1] = M.permission_spec(agent)
  return specs
end

---@param catalog table<string, Naive.OptionSpec>
---@param discovered table[]?
---@param keys table<string, string>
---@param agent table
---@return Naive.OptionSpec[]
function M.merge_discovered(catalog, discovered, keys, agent)
  for _, option in ipairs(discovered or {}) do
    local id = keys[option.id]
    if id and type(option.choices) == "table" and #option.choices > 0 then
      catalog[id] = option
    elseif id and option.type == "select" then
      local choices = M.choices(option, true)
      if #choices > 0 then
        catalog[id] = { id = id, name = option.name, default = "current", choices = choices }
      end
    end
  end
  return M.catalog_specs(catalog, agent)
end

local function spec(id, option, previous)
  local choices = M.choices(option, false)
  if #choices == 0 then return previous end
  local default = previous and previous.default
  if not M.has_choice(choices, default) then
    default = M.has_choice(choices, option.currentValue) and option.currentValue or choices[1].id
  end
  return { id = id, name = option.name, default = default, choices = choices }
end

local function merge_models(catalog, incoming, per_model, settings)
  local model = incoming.model
  if model then
    local nested = {}
    for _, choice in ipairs(catalog.model and catalog.model.choices or {}) do
      nested[choice.id] = choice.options
    end
    catalog.model = spec("model", model, catalog.model)
    for _, choice in ipairs(catalog.model and catalog.model.choices or {}) do
      choice.options = nested[choice.id]
    end
  end
  local active = model and model.currentValue or settings and settings.model
  local target
  for _, choice in ipairs(catalog.model and catalog.model.choices or {}) do
    if choice.id == active then target = choice break end
  end
  for _, id in ipairs { "reasoning", "mode" } do
    local option = incoming[id]
    if not per_model[id] or not catalog.model then
      if option then catalog[id] = spec(id, option, catalog[id]) end
    elseif target and (model or option) then
      local options = target.options or {}
      local index = #options + 1
      for i, entry in ipairs(options) do
        if entry.id == id then index = i break end
      end
      if option then
        options[index] = spec(id, option, options[index])
      elseif options[index] then
        table.remove(options, index)
      end
      target.options = #options > 0 and options or nil
      catalog[id] = nil
    end
  end
end

---@param catalog table<string, Naive.OptionSpec>
---@param config table[]?
---@param keys table<string, string>
---@param agent table
---@param settings table<string, string>?
---@return Naive.OptionSpec[]
function M.merge_config(catalog, config, keys, agent, settings)
  local incoming = {}
  for _, option in ipairs(config or {}) do
    local id = keys[option.id]
    if id and option.type == "select" and type(option.options) == "table" then
      incoming[id] = option
    end
  end
  if agent.per_model then
    merge_models(catalog, incoming, agent.per_model, settings)
    return M.catalog_specs(catalog, agent)
  end
  if next(incoming) ~= nil then
    for _, id in ipairs { "model", "reasoning", "mode" } do
      local option = incoming[id]
      if option then
        local choices = M.choices(option, true)
        catalog[id] = #choices > 0 and { id = id, name = option.name, default = "current", choices = choices } or nil
      else
        catalog[id] = nil
      end
    end
  end
  return M.catalog_specs(catalog, agent)
end

---@param config table[]?
---@param key string?
---@return string?
function M.lowest_reasoning(config, key)
  if type(config) ~= "table" or type(key) ~= "string" then
    return nil
  end
  for _, option in ipairs(config) do
    if option.id == key and option.type == "select" and type(option.options) == "table" then
      local available = {}
      for _, entry in ipairs(option.options) do
        for _, value in ipairs(entry.options or { entry }) do
          if type(value.value) == "string" then
            available[value.value] = true
          end
        end
      end
      local target = available.none and "none" or (available.low and "low" or nil)
      if target and option.currentValue ~= target then
        return target
      end
      return nil
    end
  end
  return nil
end

---@param conv table
---@param run Naive.Run?
---@param keys table<string, string>
---@param perm_by_mode table<string, string>?
function M.report(conv, run, keys, perm_by_mode)
  if not run then
    return
  end
  local values, any = {}, false
  for acp_key, option_id in pairs(keys) do
    local value = conv.settings[acp_key]
    if type(value) == "string" and value:find("%S") then
      values[option_id] = value
      any = true
    end
  end
  if perm_by_mode then
    local permission = conv.full and "full" or perm_by_mode[conv.settings.mode]
    if permission then
      values.permissions = permission
      any = true
    end
  end
  if any then
    run:options(values)
  end
end

return M
