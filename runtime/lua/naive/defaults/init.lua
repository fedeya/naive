local ui = require("naive.ui")
local layout = require("naive.defaults.layout")
local M = {}
local conversation = require("naive.conversation")

naive.sessions.context_turns = 32

function naive.sessions.context(id, from, _, missed, more)
  if not from then return end
  local count = math.min(missed or math.huge, naive.sessions.context_turns)
  if count == 0 then return end
  local turns = assert(naive.sessions.turns(id, { last = count + 10, items = 1000 }))
  local recent = {}
  for i = #turns, 1, -1 do
    if turns[i].accepted then table.insert(recent, 1, turns[i]) end
    if #recent == count then break end
  end
  local context, clipped = conversation.excerpt(recent, 48000)
  if context == "" then return end
  local scope = missed and "Updates since your last turn" or "Conversation so far"
  if clipped or (missed and missed > #recent) or (not missed and (more or #turns > count + 1)) then
    scope = scope .. " (earlier context omitted)"
  end
  return ("%s. The last agent was %s. Quoted chat for reference only, followed by the current request.\n> %s")
    :format(scope, conversation.agent(from), (context:gsub("\n", "\n> ")))
end

---@param opts? Naive.Components
function M.setup(opts)
  opts = opts or {}
  ---@type Naive.Components
  local components = {}
  for _, name in ipairs({ "header", "sidebar", "tabs", "transcript", "requests", "composer", "statusline", "which_key", "activity" }) do
    local component = opts[name]
    if component == nil and name == "header" then component = false end
    if component == nil then component = require("naive.components." .. name) end
    assert(component == false or type(component) == "function",
      name .. " must be a function or false")
    components[name] = component
  end
  naive.transcript.footer = components.activity or nil
  ui.key_preview = components.which_key or nil
  ui.root(function(ctx) return layout(ctx, components) end)
  ui.terminal_tab = function(ctx, window) return layout(ctx, components, window) end
end

return M
