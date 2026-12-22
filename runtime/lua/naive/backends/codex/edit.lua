-- One transcript item per patch, with the diff as its foldable output.
local diffs = require("naive.backends.diff")

---@type table<string, Naive.ItemStatus>
local statuses = {
  inProgress = "running", completed = "completed", failed = "failed", declined = "declined",
}

local verbs = { add = "Create  ", delete = "Delete  ", update = "Edit    " }

---@param item Naive.CodexItem
---@return Naive.ItemSnapshot?
return function(item)
  if type(item.id) ~= "string" or not item.id:find("%S") then return nil end
  local status = statuses[item.status]
  if not status or type(item.changes) ~= "table" then return nil end
  ---@type string[], string[], {path: string, kind: string, added: integer, removed: integer}[]
  local paths, body, files = {}, {}, {}
  local added, removed, verb = 0, 0, nil
  for _, change in ipairs(item.changes) do
    if type(change.path) == "string" and type(change.diff) == "string" then
      local kind = type(change.kind) == "table" and change.kind.type or "update"
      local diff = change.diff:gsub("\n$", "")
      -- New and deleted files arrive as plain content instead of a diff.
      if kind == "add" then
        diff = diffs.whole(change.diff, "add")
      elseif kind == "delete" then
        diff = diffs.whole(change.diff, "delete")
      end
      local plus, minus = diffs.count(diff)
      added, removed = added + plus, removed + minus
      paths[#paths + 1] = change.path
      files[#files + 1] = { path = change.path, kind = kind, added = plus, removed = minus }
      body[#body + 1] = change.path .. "\n" .. diff
      local this = verbs[kind] or verbs.update
      verb = (verb == nil or verb == this) and this or verbs.update
    end
  end
  if #paths == 0 then return nil end
  local title = verb .. diffs.short(paths[1])
  if #paths > 1 then title = title .. " and " .. (#paths - 1) .. " more" end
  return {
    id = item.id, kind = "edit", status = status,
    title = ("%s  +%d -%d"):format(title, added, removed),
    text = table.concat(body, "\n"), data = { files = files },
  }
end
