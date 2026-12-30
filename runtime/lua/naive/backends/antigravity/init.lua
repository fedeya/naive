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

return acp {
  name = "Antigravity",
  program = "agy",
  full_flag = "--dangerously-skip-permissions",
  full_detail = "Skip tool permission prompts",
  permissions = permissions,
  reasoning = "thought_level",
  nested_reasoning = true,
  steering = "prompt",
  discover = discover,
  history = history.load,
  cleanup = cleanup,
  format_instructions = function(text)
    return opening .. text .. closing
  end,
  is_instructions = history.is_instructions,
}
