local acp = require("naive.backends.acp")
local worker = naive --[[@as Naive.Worker]]

-- "agy models" lists each thinking level as a separate model. ACP selects
-- the base model and thought_level independently. Prefer the session's
-- exact catalog once it opens, including model-specific thinking levels.
local function discover(publish)
  local levels = { none = true, low = true, medium = true, high = true, xhigh = true, max = true }
  local models, seen = {}, {}
  worker.spawn({ "agy", "models" }, {
    cwd = os.getenv("HOME"),
    on_line = function(line)
      local id, label = line:match("^(%S+)\t(.+)$")
      if not id then return end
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
      if exit.code ~= 0 or #models == 0 then return end
      publish({
        { id = "model", name = "Model", type = "select", options = models },
        { id = "mode", name = "Mode", type = "select", options = {
          { value = "default", name = "Default" }, { value = "plan", name = "Plan" },
          { value = "accept-edits", name = "Accept edits" }, { value = "auto", name = "Auto" },
        } },
      })
    end,
  }):close()
end

return acp {
  name = "Antigravity",
  program = "agy",
  reasoning = "thought_level",
  discover = discover,
}
