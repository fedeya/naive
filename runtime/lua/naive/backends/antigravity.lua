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
      if exit.code ~= 0 or #models == 0 then return publish({}) end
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

-- agy drops both audience annotations and message IDs on session/load.
-- Delimit even custom instructions so replay doesn't depend on today's config.
local opening, closing = "<naive-instructions>\n", "\n</naive-instructions>"
local legacy = "You are running in Naive. Naive tools operate on this session.\n\n"
local function is_instructions(text)
  if text:sub(1, #opening) == opening and text:sub(-#closing) == closing then return true end
  if text:sub(1, #legacy) ~= legacy then return false end
  local body = text:sub(#legacy + 1)
  return body:find("After creating or pushing to a GitHub pull request,", 1, true) == 1
    or body:find("Naive skills are folders of instructions", 1, true) == 1
end

return acp {
  name = "Antigravity",
  program = "agy",
  full_flag = "--dangerously-skip-permissions",
  full_detail = "Skip tool permission prompts",
  reasoning = "thought_level",
  discover = discover,
  format_instructions = function(text) return opening .. text .. closing end,
  is_instructions = is_instructions,
}
