local root = ...
local path = root .. "/?.lua;" .. root .. "/?/init.lua"
local opt = root .. "/../pack/opt/?.lua;" .. root .. "/../pack/opt/?/init.lua"
table.insert(package.searchers, 2, function(name)
  local module = name:match("^naive%.(.+)$")
  local shared = name == "naive.backends.options" or name == "naive.backends.locate"
  if not module or name:match("^naive%.backends%.") and not shared
    or name == "naive.rpc" or name == "naive.defaults.backends" then return end
  local file = package.searchpath(name, path) or package.searchpath(module, opt)
  if file then return assert(loadfile(file, "t")), file end
end)
