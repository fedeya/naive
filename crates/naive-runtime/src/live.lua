-- Resolve the same UI modules as build.rs, even when an init file replaces
-- package.path. Provider modules still belong to the backend's Lua state.
local root = ...
local path = root .. "/?.lua;" .. root .. "/?/init.lua"
table.insert(package.searchers, 2, function(name)
  if not name:match("^naive%.") or name:match("^naive%.backends%.")
    or name == "naive.rpc" or name == "naive.defaults.backends" then return end
  local file = package.searchpath(name, path)
  if file then return assert(loadfile(file, "t")), file end
end)
