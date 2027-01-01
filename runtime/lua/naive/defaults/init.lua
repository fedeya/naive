local M = {}
local remove_hints
local booted, cleared = false, false
local disabled = {}

local manifest = {
  { module = "naive.defaults.instructions", role = "daemon" },
  { module = "naive.defaults.tools", role = "daemon" },
  { module = "naive.defaults.commands", role = "client" },
  { module = "naive.defaults.keymaps", role = "client" },
  { module = "naive.checkouts", role = "daemon" },
  { module = "naive.backfill", role = "daemon" },
  { module = "naive.handoff" },
  { module = "naive.idle", role = "daemon" },
  { module = "naive.lineage", role = "daemon" },
  { module = "naive.moves" },
  { module = "naive.titles", role = "daemon" },
  { module = "naive.sounds", role = "client", plugin = true },
  { module = "naive.recap", plugin = true },
  { module = "naive.suggestions" },
  { module = "naive.defaults.daemon", role = "daemon" },
  { module = "naive.reports", role = "client" },
  { module = "naive.scheduled_prompts", role = "client" },
  { module = "naive.notifications", role = "client" },
  { module = "naive.clipboard", role = "client" },
  { module = "naive.jumplist", role = "client" },
  { module = "naive.diff", role = "client" },
  { module = "naive.mermaid", role = "client" },
}

---@param module string
function M.disable(module)
  assert(not booted, "defaults have already booted")
  assert(type(module) == "string" and module ~= "", "expected a default module name")
  for _, entry in ipairs(manifest) do
    if entry.module == module then
      disabled[module] = true
      return
    end
  end
  error("unknown default module: " .. module, 2)
end

function M.clear()
  assert(not booted, "defaults have already booted")
  cleared = true
end

---@return string[]
function M.list()
  local names = {}
  for _, entry in ipairs(manifest) do
    names[#names + 1] = entry.module
  end
  return names
end

---@param opts? Naive.Components
local function configure(opts)
  local ui = require("naive.ui")
  local layout = require("naive.defaults.layout")
  opts = opts or {}
  assert(opts.leader == nil or type(opts.leader) == "boolean", "leader must be a boolean")
  if opts.leader ~= nil and not disabled["naive.defaults.keymaps"] then
    require("naive.defaults.keymaps").set_leader(opts.leader)
  end
  ---@type Naive.Components
  local components = {}
  for _, name in ipairs({ "header", "sidebar", "settled", "tabs", "transcript", "queued", "requests", "composer", "statusline", "which_key", "activity" }) do
    local component = opts[name]
    if component == nil and name == "header" then component = false end
    if component == nil then component = require("naive.components." .. name) end
    assert(component == false or type(component) == "function",
      name .. " must be a function or false")
    components[name] = component
  end
  assert(opts.conversation == nil or type(opts.conversation) == "function", "conversation must be a function")
  components.conversation = opts.conversation
  naive.transcript.footer = components.activity or nil
  if remove_hints then remove_hints() remove_hints = nil end
  local hints = components.which_key
  if hints then
    remove_hints = ui.float {
      focusable = false,
      render = function(ctx)
        if ctx.keys then return hints(ctx.keys) end
      end,
    }
  end
  naive.tabs.install(function(ctx) return layout(ctx, components) end,
    function(ctx, window) return layout(ctx, components, window) end)
end

---@param opts? Naive.Components
function M.setup(opts)
  if cleared then return end
  if not booted then
    booted = true
    for _, entry in ipairs(manifest) do
      local applies = not entry.role or naive.role == "combined" or naive.role == entry.role
      if applies and not disabled[entry.module] then
        if entry.plugin then naive.pack.add(entry.module) else require(entry.module) end
      end
    end
  end
  if naive.role ~= "daemon" then configure(opts) end
end

function M._auto()
  if booted or cleared then return end
  if naive.role == "daemon" then return M.setup() end
  local ui = naive.ui
  local root, owner = ui.root(), ui.layout_owner
  local notify, footer = naive.notify, naive.transcript.footer
  M.setup()
  if root then ui.root(root, owner) end
  if notify then naive.notify = notify end
  if footer then naive.transcript.footer = footer end
end

return M
