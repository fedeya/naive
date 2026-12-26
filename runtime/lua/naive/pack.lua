---@class Naive.Pack
local M = {}

---@class Naive.Plugin
---@field name string
---@field module string
---@field desc string
---@field enabled boolean

---@type table<string, Naive.Plugin>
local plugins = {}
local loading = {}

---Register a module without requiring it.
---@param name string
---@param spec {module: string, desc: string}
function M.register(name, spec)
  assert(type(name) == "string" and name:match("^[%w_.-]+$"), "invalid plugin name")
  assert(not plugins[name], "duplicate plugin: " .. name)
  assert(type(spec.module) == "string" and spec.module:find("%S"), "expected a plugin module")
  assert(type(spec.desc) == "string", "expected a plugin description")
  plugins[name] = { name = name, module = spec.module, desc = spec.desc, enabled = false }
end

-- A plugin may already be active through a direct setup() call in init.lua.
---@param plugin Naive.Plugin
---@return boolean
local function active(plugin)
  local mod = package.loaded[plugin.module]
  return plugin.enabled or (type(mod) == "table" and type(mod.is_enabled) == "function" and mod.is_enabled() == true)
end

---@return Naive.Plugin[]
function M.list()
  local items = {}
  for name, plugin in pairs(plugins) do
    items[#items + 1] = { name = name, module = plugin.module, desc = plugin.desc, enabled = active(plugin) }
  end
  table.sort(items, function(a, b) return a.name < b.name end)
  return items
end

---Run setup once per workspace. Leave a failed plugin available for retry.
---@param name string
---@param opts? table
function M.enable(name, opts)
  local plugin = assert(plugins[name], "unknown plugin: " .. tostring(name))
  assert(not loading[name], "recursive plugin activation: " .. name)
  if active(plugin) then
    assert(opts == nil, "plugin already enabled: " .. name)
    return
  end
  loading[name] = true
  local ok, err = pcall(function()
    local mod = require(plugin.module)
    assert(type(mod) == "table" and type(mod.setup) == "function", "expected setup() in " .. plugin.module)
    mod.setup(opts)
  end)
  loading[name] = nil
  if not ok then error(err, 0) end
  plugin.enabled = true
end

function M.show()
  ---@type Naive.SelectOptions<Naive.Plugin>
  local opts = {
    header = "Plugins", action = "enable until restart", empty = "No optional plugins",
    format_item = function(plugin)
      return plugin.name .. (plugin.enabled and "  [on]" or "  [off]"), plugin.desc
    end,
    preview = function(plugin)
      return ("Module   %s\n\nEnable at startup in init.lua\nnaive.pack.enable(%q)"):format(plugin.module, plugin.name)
    end,
  }
  opts.on_move = function(plugin) opts.action = plugin.enabled and "close" or "enable until restart" end
  naive.ui.select(M.list(), opts, function(plugin)
    if not plugin or plugin.enabled then return end
    M.enable(plugin.name)
    naive.notify("Enabled " .. plugin.name .. " until restart")
  end)
end

return M
