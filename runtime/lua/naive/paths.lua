local M = {}

---@return string
function M.data()
  local function absolute(name)
    local path = os.getenv(name)
    return path and path:sub(1, 1) == "/" and path or nil
  end
  local data = absolute("NAIVE_DATA_DIR")
    or (absolute("XDG_DATA_HOME") or os.getenv("HOME") .. "/.local/share") .. "/naive"
  return (data:gsub("/+$", ""))
end

return M
