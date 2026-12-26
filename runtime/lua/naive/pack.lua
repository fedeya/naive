---@class Naive.PluginSource
---@field line string
---@field readme string

---@class Naive.Plugin
---@field readme string
---@field name string
---@field module string
---@field desc string
---@field enabled boolean
---@field bundled? boolean Listed in the catalog.
---@field done table<string, true> The halves that are set up.

-- The halves of a package. A client that cannot show it should not leave its
-- work running in the daemon, so the client goes first.
local sides = {}
if naive.role ~= "daemon" then sides[#sides + 1] = "client" end
if naive.role ~= "client" then sides[#sides + 1] = "daemon" end

-- A plugin may already be active through a direct setup() call in init.lua.
---@param plugin Naive.Plugin
---@return boolean
local function active(plugin)
  local mod = package.loaded[plugin.module]
  return plugin.enabled or (type(mod) == "table" and type(mod.is_enabled) == "function" and mod.is_enabled() == true)
end

---Whether `require` would find a module, without running it.
---@param module string
---@return boolean
local function exists(module)
  if package.loaded[module] then return true end
  for _, search in ipairs(package.searchers) do
    -- A file with a syntax error exists too. Requiring it explains the problem.
    local ok, loader = pcall(search, module)
    if not ok or type(loader) == "function" then return true end
  end
  return false
end

---What to run on this side, by name. A package has `daemon.lua` and
---`client.lua`, or one module. That module returns `setup`, or `daemon` and
---`client` functions.
---@param module string
---@return {name: string, run: fun(opts?: table)}[]
local function entries_of(module)
  local list = {}
  if exists(module .. ".daemon") or exists(module .. ".client") then
    for _, side in ipairs(sides) do
      local name = module .. "." .. side
      if exists(name) then
        list[#list + 1] = { name = side, run = function(opts)
          local half = require(name)
          assert(type(half) == "table" and type(half.setup) == "function", "expected setup() in " .. name)
          half.setup(opts)
        end }
      end
    end
    return list
  end
  local mod = require(module)
  assert(type(mod) == "table", "expected a table from " .. module)
  if type(mod.setup) == "function" then return { { name = "setup", run = mod.setup } } end
  assert(type(mod.daemon) == "function" or type(mod.client) == "function", "expected setup() in " .. module)
  for _, side in ipairs(sides) do
    if type(mod[side]) == "function" then list[#list + 1] = { name = side, run = mod[side] } end
  end
  return list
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
      name = name, module = module, enabled = false, bundled = true, done = {},
      readme = entry.readme, desc = entry.line:match("^%-%- (.-)%s*$") or "",
    }
  end

  ---@return Naive.Plugin[]
  function M.list()
    local items = {}
    for module, plugin in pairs(plugins) do
      if plugin.bundled then
        items[#items + 1] = {
          name = plugin.name, module = module, desc = plugin.desc, readme = plugin.readme, enabled = active(plugin),
        }
      end
    end
    table.sort(items, function(a, b) return a.name < b.name end)
    return items
  end

  ---Any other package that `require` finds, such as one in a plugin directory.
  ---@param module string
  ---@return Naive.Plugin?
  local function installed(module)
    if type(module) ~= "string" then return end
    if exists(module) or exists(module .. ".daemon") or exists(module .. ".client") then
      return { name = module, module = module, enabled = false, done = {}, readme = "", desc = "" }
    end
  end

  ---Set up the halves of a package that belong to this role, once per workspace.
  ---Leave a failed plugin available for retry.
  ---@param module string Full Lua module name, for example "naive.epic".
  ---@param opts? table
  function M.add(module, opts)
    local plugin = assert(plugins[module] or installed(module), "unknown plugin: " .. tostring(module))
    plugins[module] = plugin
    assert(not loading[module], "recursive plugin activation: " .. module)
    if active(plugin) then
      assert(opts == nil, "plugin already enabled: " .. module)
      return
    end
    loading[module] = true
    local ok, err = pcall(function()
      for _, entry in ipairs(entries_of(module)) do
        -- A retry must not repeat the half that worked.
        if not plugin.done[entry.name] then
          entry.run(opts)
          plugin.done[entry.name] = true
        end
      end
    end)
    loading[module] = nil
    if not ok then error(err, 0) end
    plugin.enabled = true
  end

  ---Enable a package from a client, along with its half in the daemon.
  ---@param module string
  function M.enable(module)
    M.add(module)
    if naive.role ~= "client" then return end
    naive.bridge.call("naive.pack.add", module, function(_, reason)
      if reason then naive.notify(reason, { kind = "error" }) end
    end)
  end
  if naive.role == "daemon" then naive.bridge.handle("naive.pack.add", function(module) M.add(module) end) end

  function M.show()
    require("naive.plugins")()
  end

  return M
end
