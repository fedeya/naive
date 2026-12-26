-- Resolve the same UI modules as build.rs, even when an init file replaces
-- package.path. Provider modules still belong to the backend's Lua state.
local root = ...
local path = root .. "/?.lua;" .. root .. "/?/init.lua"
local opt = root .. "/../pack/opt/?.lua;" .. root .. "/../pack/opt/?/init.lua"
-- Look here after the runtimepath, like the bundled modules in other builds.
table.insert(package.searchers, 2, function(name)
  local module = name:match("^naive%.(.+)$")
  if not module or name:match("^naive%.backends%.")
    or name == "naive.rpc" or name == "naive.defaults.backends" then return end
  local file = package.searchpath(name, path) or package.searchpath(module, opt)
  if file then return assert(loadfile(file, "t")), file end
end)
