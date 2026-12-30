local acp = require("naive.backends.acp")
local history = require("naive.backends.antigravity.history")
local worker = naive --[[@as Naive.Worker]]

local level_order = { "none", "low", "medium", "high", "xhigh", "max" }
local level_labels = {
  none = "None",
  low = "Low",
  medium = "Medium",
  high = "High",
  xhigh = "Extra",
  max = "Max",
}

local function discover(publish)
  local models, by_id = {}, {}
  worker
    .spawn({ "agy", "models" }, {
      cwd = os.getenv("HOME"),
      on_line = function(line)
        local id, label = line:match("^(%S+)\t(.+)$")
        if not id then
          return
        end
        local base, level = id:match("^(.+)%-(%w+)$")
        local title, suffix = label:match("^(.+) %((%w+)%)$")
        local thinking
        if suffix and suffix:lower() == level and level_labels[level] then
          id, label, thinking = base, title, level
        end
        local entry = by_id[id]
        if not entry then
          entry = { id = id, label = label, levels = {} }
          by_id[id] = entry
          models[#models + 1] = entry
        end
        if thinking and not entry.levels[thinking] then
          entry.levels[thinking] = level_labels[thinking]
          entry.default_level = entry.default_level or thinking
        end
      end,
      on_exit = function(exit)
        if exit.code ~= 0 or #models == 0 then
          return publish {}
        end
        local choices = {}
        for _, entry in ipairs(models) do
          local levels = {}
          for _, level in ipairs(level_order) do
            local title = entry.levels[level]
            if title then
              levels[#levels + 1] = { id = level, label = title }
            end
          end
          choices[#choices + 1] = {
            id = entry.id,
            label = entry.label,
            options = #levels > 0 and {
              {
                id = "reasoning",
                name = "Thinking Level",
                default = entry.default_level,
                choices = levels,
              },
            } or nil,
          }
        end
        publish {
          { id = "model", name = "Model", default = choices[1].id, choices = choices },
        }
      end,
    })
    :close()
end

local function cleanup(id)
  if type(id) ~= "string" or not id:match("^[%w-]+$") then
    return
  end
  worker
    .spawn({ "agy", "conversations", "clean", "-y", id }, {
      cwd = os.getenv("HOME"),
      on_line = function() end,
      on_exit = function() end,
    })
    :close()
end

local opening, closing = "<naive-instructions>\n", "\n</naive-instructions>"

local permissions = {
  {
    id = "default",
    mode = "default",
    label = "Agent rules",
    detail = "Follow your Antigravity permission rules",
  },
  {
    id = "workspace",
    mode = "accept-edits",
    label = "Edit project",
    detail = "Edits files, asks for other commands",
  },
  {
    id = "plan",
    mode = "plan",
    label = "Plan",
    detail = "Plan carefully before making changes",
  },
  {
    id = "auto",
    mode = "auto",
    label = "Auto",
    detail = "Approves safe edits and commands",
  },
  {
    id = "full",
    full = true,
    label = "Full access",
    detail = "Skip tool permission prompts",
  },
}

local function supports_system_prompt(agent_caps)
  local agent_meta = type(agent_caps._meta) == "table" and agent_caps._meta or {}
  local antigravity_meta = type(agent_meta.antigravity) == "table" and agent_meta.antigravity or {}
  local system_prompt = type(antigravity_meta.systemPrompt) == "table" and antigravity_meta.systemPrompt or {}
  return system_prompt.append == true
end

local function session_meta(instructions)
  return { antigravity = { systemPrompt = { append = instructions } } }
end

local function turn_usage(update)
  local meta = type(update._meta) == "table" and update._meta.antigravity or nil
  return type(meta) == "table" and meta.turnUsage or nil
end

local function merge_discovered(catalog, discovered)
  for _, spec in ipairs(discovered or {}) do
    if spec.id and type(spec.choices) == "table" and #spec.choices > 0 then
      catalog[spec.id] = spec
    end
  end
end

local function merge_config(catalog, incoming, settings, opts)
  local model_opt = incoming.model
  if model_opt then
    local prev_by_id = {}
    if catalog.model then
      for _, choice in ipairs(catalog.model.choices) do
        prev_by_id[choice.id] = choice
      end
    end
    local choices = opts.choices(model_opt, false)
    if #choices > 0 then
      for _, choice in ipairs(choices) do
        local prev = prev_by_id[choice.id]
        if prev and prev.options then
          choice.options = prev.options
        end
      end
      local prev_default = catalog.model and catalog.model.default
      local default = opts.has_choice(choices, prev_default) and prev_default
        or opts.has_choice(choices, model_opt.currentValue) and model_opt.currentValue
        or choices[1].id
      catalog.model = { id = "model", name = model_opt.name, default = default, choices = choices }
    end
  end

  local reasoning_opt = incoming.reasoning
  local active_model = (model_opt and model_opt.currentValue) or (settings and settings.model)
  local target
  if catalog.model and type(active_model) == "string" then
    for _, choice in ipairs(catalog.model.choices) do
      if choice.id == active_model then
        target = choice
        break
      end
    end
  end
  if target then
    if reasoning_opt then
      local choices = opts.choices(reasoning_opt, false)
      if #choices > 0 then
        local prev = target.options and target.options[1]
        local prev_default = prev and prev.default
        local default = opts.has_choice(choices, prev_default) and prev_default
          or opts.has_choice(choices, reasoning_opt.currentValue) and reasoning_opt.currentValue
          or choices[1].id
        target.options = {
          { id = "reasoning", name = reasoning_opt.name, default = default, choices = choices },
        }
      end
    elseif model_opt then
      target.options = nil
    end
    catalog.reasoning = nil
  elseif reasoning_opt and not catalog.model then
    local choices = opts.choices(reasoning_opt, false)
    if #choices > 0 then
      local prev_default = catalog.reasoning and catalog.reasoning.default
      local default = opts.has_choice(choices, prev_default) and prev_default
        or opts.has_choice(choices, reasoning_opt.currentValue) and reasoning_opt.currentValue
        or choices[1].id
      catalog.reasoning = { id = "reasoning", name = reasoning_opt.name, default = default, choices = choices }
    end
  end

  local mode_opt = incoming.mode
  if mode_opt then
    local choices = opts.choices(mode_opt, false)
    if #choices > 0 then
      local prev_default = catalog.mode and catalog.mode.default
      local default = opts.has_choice(choices, prev_default) and prev_default
        or opts.has_choice(choices, mode_opt.currentValue) and mode_opt.currentValue
        or choices[1].id
      catalog.mode = { id = "mode", name = mode_opt.name, default = default, choices = choices }
    end
  end
end

return acp {
  name = "Antigravity",
  program = "agy",
  full_flag = "--dangerously-skip-permissions",
  full_detail = "Skip tool permission prompts",
  permissions = permissions,
  reasoning = "thought_level",
  steering = "prompt",
  discover = discover,
  merge_discovered = merge_discovered,
  merge_config = merge_config,
  supports_system_prompt = supports_system_prompt,
  session_meta = session_meta,
  turn_usage = turn_usage,
  history = history.load,
  cleanup = cleanup,
  format_instructions = function(text)
    return opening .. text .. closing
  end,
  is_instructions = history.is_instructions,
}
