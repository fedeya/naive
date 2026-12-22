-- One transcript item per patch, with the diff as its foldable output.
---@type table<string, Naive.ItemStatus>
local statuses = {
  inProgress = "running", completed = "completed", failed = "failed", declined = "declined",
}

---@param diff string
---@param kind string
---@return integer added, integer removed
local function count(diff, kind)
  local added, removed = 0, 0
  for line in diff:gmatch("[^\n]+") do
    -- New and deleted files arrive as plain content instead of a diff.
    if kind == "add" then
      added = added + 1
    elseif kind == "delete" then
      removed = removed + 1
    elseif line:sub(1, 1) == "+" and line:sub(1, 4) ~= "+++ " then
      added = added + 1
    elseif line:sub(1, 1) == "-" and line:sub(1, 4) ~= "--- " then
      removed = removed + 1
    end
  end
  return added, removed
end

-- Turn the content of a new or deleted file into a diff of all its lines.
---@param content string
---@param kind string
---@return string
local function whole(content, kind)
  ---@type string[]
  local lines = {}
  local sign = kind == "add" and "+" or "-"
  if content:sub(-1) ~= "\n" then content = content .. "\n" end
  for line in content:gmatch("(.-)\n") do lines[#lines + 1] = sign .. line end
  local range = kind == "add" and "@@ -0,0 +1,%d @@\n" or "@@ -1,%d +0,0 @@\n"
  return range:format(#lines) .. table.concat(lines, "\n")
end

-- Paths arrive absolute. The full one stays in the expanded output.
---@param path string
---@return string
local function short(path)
  return path:match("[^/]+/[^/]+/[^/]+$") or path
end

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
      local plus, minus = count(change.diff, kind)
      added, removed = added + plus, removed + minus
      paths[#paths + 1] = change.path
      files[#files + 1] = { path = change.path, kind = kind, added = plus, removed = minus }
      local diff = change.diff:gsub("\n$", "")
      if kind ~= "update" and change.diff ~= "" then diff = whole(change.diff, kind) end
      body[#body + 1] = change.path .. "\n" .. diff
      local this = verbs[kind] or verbs.update
      verb = (verb == nil or verb == this) and this or verbs.update
    end
  end
  if #paths == 0 then return nil end
  local title = verb .. short(paths[1])
  if #paths > 1 then title = title .. " and " .. (#paths - 1) .. " more" end
  return {
    id = item.id, kind = "edit", status = status,
    title = ("%s  +%d -%d"):format(title, added, removed),
    text = table.concat(body, "\n"), data = { files = files },
  }
end
