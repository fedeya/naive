local images = require("naive.backends.images")

---@param item Naive.CodexItem
---@param cwd string?
---@param completed boolean
---@param restored? boolean
---@return Naive.ItemSnapshot?
return function(item, cwd, completed, restored)
  if type(item.id) ~= "string" or not item.id:find("%S") then return nil end
  local path = item.path
  if type(path) ~= "string" or not path:find("%S") then return nil end
  local absolute = path:sub(1, 1) == "/" and path or cwd and (cwd .. "/" .. path)
  local thumbnail = completed and absolute and images.file(absolute, restored) or nil
  local name = path:match("([^/]+)$") or path
  return {
    id = item.id, kind = "tool", status = completed and "completed" or "running",
    title = "View    " .. name, text = path,
    data = { tool = "view_image", path = path, thumbnail = thumbnail },
  }
end
