-- Path helpers. They only handle text, except for `root`.
local fs = ...

---Join parts with one slash between them. An absolute part starts over.
---@param ... string
---@return string
function fs.join(...)
  local path = ""
  for _, part in ipairs({ ... }) do
    assert(type(part) == "string", "expected path parts")
    if part:sub(1, 1) == "/" or path == "" then
      path = part
    elseif part ~= "" then
      path = path:gsub("/+$", "") .. "/" .. part
    end
  end
  return path
end

---Expand `~`, then resolve `.`, `..` and repeated slashes without reading the
---disk. Pass a base to resolve a relative path.
---@param path string
---@param base? string
---@return string
function fs.normalize(path, base)
  if path == "~" or path:sub(1, 2) == "~/" then
    path = assert(os.getenv("HOME"), "HOME is not set") .. path:sub(2)
  elseif base then
    path = fs.join(base, path)
  end
  local absolute, parts = path:sub(1, 1) == "/", {}
  for part in path:gmatch("[^/]+") do
    if part == ".." and #parts > 0 and parts[#parts] ~= ".." then
      parts[#parts] = nil
    elseif part ~= "." and not (part == ".." and absolute) then
      parts[#parts + 1] = part
    end
  end
  local text = table.concat(parts, "/")
  return absolute and "/" .. text or text == "" and "." or text
end

---@param path string
---@return string
function fs.basename(path)
  return path:match("([^/]+)/*$") or path:sub(1, 1)
end

---The directory that contains a path. The parent of `/` is `/`.
---@param path string
---@return string
function fs.dirname(path)
  local trimmed = path:gsub("/+$", "")
  if trimmed == "" then return path:sub(1, 1) == "/" and "/" or "." end
  local parent = trimmed:match("^(.*)/[^/]*$")
  if not parent then return "." end
  parent = parent:gsub("/+$", "")
  return parent == "" and "/" or parent
end

---The text after the last dot, without it. Dotfiles have none.
---@param path string
---@return string?
function fs.extension(path)
  return fs.basename(path):match("^.+%.([^.]+)$")
end

---The part of a path below a directory, or nil if it is outside.
---@param path string
---@param directory string
---@return string?
function fs.relative(path, directory)
  path, directory = fs.normalize(path), fs.normalize(directory)
  if path == directory then return "." end
  local prefix = directory == "/" and "/" or directory .. "/"
  if path:sub(1, #prefix) == prefix then return path:sub(#prefix + 1) end
end

---The nearest directory, starting at the path, that contains any marker.
---@param path string
---@param markers string|string[]
---@return string?
function fs.root(path, markers)
  if type(markers) == "string" then markers = { markers } end
  path = fs.normalize(path)
  assert(path:sub(1, 1) == "/", "expected an absolute path")
  while true do
    for _, marker in ipairs(markers) do
      if fs.stat(fs.join(path, marker), { follow = false }) then return path end
    end
    if path == "/" then return end
    path = fs.dirname(path)
  end
end

return fs
