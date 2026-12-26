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
    plugins[name] = {
      name = name, module = "naive." .. name, enabled = false,
      readme = entry.readme, desc = entry.line:match("^%-%- (.-)%s*$") or "",
    }
  end

  ---@return Naive.Plugin[]
  function M.list()
    local items = {}
    for name, plugin in pairs(plugins) do
      items[#items + 1] = {
        name = name, module = plugin.module, desc = plugin.desc, readme = plugin.readme, enabled = active(plugin),
      }
    end
    table.sort(items, function(a, b) return a.name < b.name end)
    return items
  end

  ---Run setup once per workspace. Leave a failed plugin available for retry.
  ---@param name string
  ---@param opts? table
  function M.add(name, opts)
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
    local resource = naive.resources.get_or_create { uri = "plugins://all", scope = "client" }
    naive.windows.open(resource, { tab = true, reuse = true })
  end

  return M
end
