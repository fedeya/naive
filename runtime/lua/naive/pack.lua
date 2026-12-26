---@class Naive.PluginSource
---@field line string
---@field readme string

---@class Naive.Plugin
---@field readme string
---@field name string
---@field module string
---@field desc string
---@field enabled boolean

-- A plugin may already be active through a direct setup() call in init.lua.
---@param plugin Naive.Plugin
---@return boolean
local function active(plugin)
  local mod = package.loaded[plugin.module]
  return plugin.enabled or (type(mod) == "table" and type(mod.is_enabled) == "function" and mod.is_enabled() == true)
end

---@param entries table<string, Naive.PluginSource>
---@return Naive.Pack
return function(entries)
  ---@class Naive.Pack
  local M = {}
  ---@type table<string, Naive.Plugin>
  local plugins = {}
  local loading = {}
  for name, entry in pairs(entries) do
    local module = "naive." .. name
    plugins[module] = {
      name = name, module = module, enabled = false,
      readme = entry.readme, desc = entry.line:match("^%-%- (.-)%s*$") or "",
    }
  end

  ---@return Naive.Plugin[]
  function M.list()
    local items = {}
    for module, plugin in pairs(plugins) do
      items[#items + 1] = {
        name = plugin.name, module = module, desc = plugin.desc, readme = plugin.readme, enabled = active(plugin),
      }
    end
    table.sort(items, function(a, b) return a.name < b.name end)
    return items
  end

  ---Run setup once per workspace. Leave a failed plugin available for retry.
  ---@param module string Full Lua module name, for example "naive.epic".
  ---@param opts? table
  function M.add(module, opts)
    local plugin = assert(plugins[module], "unknown plugin: " .. tostring(module))
    assert(not loading[module], "recursive plugin activation: " .. module)
    if active(plugin) then
      assert(opts == nil, "plugin already enabled: " .. module)
      return
    end
    loading[module] = true
    local ok, err = pcall(function()
      local mod = require(module)
      assert(type(mod) == "table" and type(mod.setup) == "function", "expected setup() in " .. module)
      mod.setup(opts)
    end)
    loading[module] = nil
    if not ok then error(err, 0) end
    plugin.enabled = true
  end

  function M.show()
    require("naive.plugins")()
  end

  return M
end
