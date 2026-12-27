local acp = require("naive.backends.acp")
local history = require("naive.backends.antigravity.history")
local worker = naive --[[@as Naive.Worker]]

local function discover(publish)
  local levels = { none = true, low = true, medium = true, high = true, xhigh = true, max = true }
  local models, seen = {}, {}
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
        if suffix and suffix:lower() == level and levels[level] then
          id, label = base, title
        end
        if not seen[id] then
          seen[id] = true
          table.insert(models, { value = id, name = label })
        end
      end,
      on_exit = function(exit)
        if exit.code ~= 0 or #models == 0 then
          return publish {}
        end
        publish {
          { id = "model", name = "Model", type = "select", options = models },
          {
            id = "mode",
            name = "Mode",
            type = "select",
            options = {
              { value = "default", name = "Default" },
              { value = "plan", name = "Plan" },
              { value = "accept-edits", name = "Accept edits" },
              { value = "auto", name = "Auto" },
            },
          },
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

return acp {
  name = "Antigravity",
  program = "agy",
  full_flag = "--dangerously-skip-permissions",
  full_detail = "Skip tool permission prompts",
  reasoning = "thought_level",
  steering = "prompt",
  discover = discover,
  history = history.load,
  cleanup = cleanup,
  format_instructions = function(text)
    return opening .. text .. closing
  end,
  is_instructions = history.is_instructions,
}
