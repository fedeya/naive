local function path()
  return require("naive.paths").data() .. "/remote.json"
end

---A name that tells a computer apart from the others and from this one.
---@param name string
---@param taken table<string, boolean>
---@return string
local function unique(name, taken)
  local base, number = name, 2
  while name == "local" or taken[name] do
    name, number = base .. "-" .. number, number + 1
  end
  return name
end

---@return {mounted: table<string, boolean>, computers: Naive.RemoteComputer[], sharing?: {transport: string, port: integer, socket: string, forwarded?: boolean}}
local function load()
  local file <close> = io.open(path(), "rb")
  local saved = file and naive.json.decode(file:read("a"))
  saved = type(saved) == "table" and saved or {}
  saved.computers = saved.computers or {}
  saved.mounted = saved.mounted or {}
  local taken = {}
  for _, computer in ipairs(saved.computers) do
    taken[computer.name] = true
  end
  for _, computer in ipairs(saved.computers) do
    if computer.name == "local" then
      computer.name = unique("local", taken)
      taken[computer.name] = true
    end
  end
  return saved
end

local function save(change)
  local lock <close> = assert(naive.fs.lock(path() .. ".lock"))
  local saved = load()
  if change(saved) == false then
    return
  end
  if #saved.computers == 0 then
    saved.computers = nil
  end
  if not next(saved.mounted) then
    saved.mounted = nil
  end
  local partial = path() .. ".partial"
  local file = assert(io.open(partial, "wb"))
  local written = file:write(naive.json.encode(saved))
  if not (file:close() and written and os.rename(partial, path())) then
    error("Cannot save " .. path(), 0)
  end
end

return { load = load, save = save, unique = unique }
