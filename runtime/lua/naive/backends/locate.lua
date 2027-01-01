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

local M = {}

local function home(variable, suffix)
  local value = os.getenv(variable)
  return value and value ~= "" and value or assert(os.getenv("HOME")) .. suffix
end

function M.projects()
  return home("CLAUDE_CONFIG_DIR", "/.claude") .. "/projects"
end

function M.codex(id)
  local root = home("CODEX_HOME", "/.codex")
  return locate(root .. "/sessions", 3, id .. ".jsonl", true)
    or locate(root .. "/archived_sessions", 0, id .. ".jsonl", true)
end

local path_cache = {}
local path_cache_count = 0

---@param id string
---@param offline? boolean
---@return string?
function M.claude(id, offline)
  if not id:match("^[%w-]+$") then return end
  local root = M.projects()
  if offline then return locate(root, 1, id .. ".jsonl", true) end
  local cache_key = root .. "\0" .. id
  local cached = path_cache[cache_key]
  if cached then
    local stat = fs.stat(cached)
    if stat and stat.type == "file" then return cached end
    path_cache[cache_key] = nil
    path_cache_count = path_cache_count - 1
  end
  local path = locate(root, 1, id .. ".jsonl")
  if path then
    if path_cache_count >= 256 then
      path_cache = {}
      path_cache_count = 0
    end
    path_cache[cache_key] = path
    path_cache_count = path_cache_count + 1
  end
  return path
end

return M
