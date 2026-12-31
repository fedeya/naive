local fs = (naive --[[@as Naive.Worker]]).fs

local function locate(dir, depth, filename, suffix)
  if depth == 0 and not suffix then
    local path = dir .. "/" .. filename
    local stat = fs.stat(path)
    if stat and stat.type == "file" then
      return path
    end
    return
  end
  for _, entry in ipairs(fs.list(dir) or {}) do
    if depth == 0 then
      if entry.type == "file" and (entry.name == filename or entry.name:sub(-#filename - 1) == "-" .. filename) then
        return dir .. "/" .. entry.name
      end
    elseif entry.type == "directory" or entry.type == "link" and not suffix then
      local path = locate(dir .. "/" .. entry.name, depth - 1, filename, suffix)
      if path then
        return path
      end
    end
  end
end

return locate
