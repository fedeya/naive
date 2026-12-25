-- Where Naive and its plugins keep files. Pass a plugin name to get a
-- directory of its own, which exists once the function returns.
local M = {}

---@param name string
---@return string?
local function absolute(name)
  local path = os.getenv(name)
  return path and path:sub(1, 1) == "/" and path or nil
end

---@param variable string
---@param default string Below the home directory.
---@return string
local function xdg(variable, default)
  return (absolute(variable) or assert(os.getenv("HOME"), "HOME is not set") .. "/" .. default) .. "/naive"
end

---@param path string
---@return string
local function trim(path) return (path:gsub("/+$", "")) end

---@param root string
---@param name string
---@return string
local function own(root, name)
  assert(type(name) == "string" and name:find("^[%w_-][%w._-]*$"),
    "expected a plugin name with letters, digits, dots, dashes or underscores")
  local path = root .. "/" .. name
  -- Prompts and tokens can end up here. Other users have no reason to read it.
  assert(naive.fs.mkdir(path, { mode = "700" }))
  return path
end

-- A workspace with its own data directory, such as a test, shares nothing.
---@param variable string
---@param default string
---@param isolated string
---@return string
local function beside(variable, default, isolated)
  local data = absolute("NAIVE_DATA_DIR")
  return data and trim(data) .. "/" .. isolated or trim(xdg(variable, default))
end

---Files to keep. Without a name, the directory that Naive itself uses.
---@param name? string
---@return string
function M.data(name)
  local root = trim(absolute("NAIVE_DATA_DIR") or xdg("XDG_DATA_HOME", ".local/share"))
  return name and own(root .. "/plugins", name) or root
end

---Files that are safe to lose, such as logs and the last position.
---@param name? string
---@return string
function M.state(name)
  local root = beside("XDG_STATE_HOME", ".local/state", "state")
  return name and own(root, name) or root
end

---Files that a plugin can create again.
---@param name? string
---@return string
function M.cache(name)
  local root = beside("XDG_CACHE_HOME", ".cache", "cache")
  return name and own(root, name) or root
end

---Where Naive looks for init.lua when there is no `--config`.
---@return string
function M.config() return trim(xdg("XDG_CONFIG_HOME", ".config")) end

return M
