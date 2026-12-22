-- Unified diffs for adapters whose agent reports edits in other shapes.
local M = {}

local CONTEXT = 3

---@param content string
---@return string[]
local function split(content)
  ---@type string[]
  local lines = {}
  if content == "" then return lines end
  if content:sub(-1) ~= "\n" then content = content .. "\n" end
  for line in content:gmatch("(.-)\n") do lines[#lines + 1] = line end
  return lines
end

---The content of a new or deleted file as a diff of all its lines.
---@param content string
---@param kind "add"|"delete"
---@return string
function M.whole(content, kind)
  local lines = split(content)
  if #lines == 0 then return "" end
  local sign = kind == "add" and "+" or "-"
  local range = kind == "add" and "@@ -0,0 +1,%d @@\n" or "@@ -1,%d +0,0 @@\n"
  return range:format(#lines) .. sign .. table.concat(lines, "\n" .. sign)
end

---One hunk from the first to the last line that differs.
---@param before string
---@param after string
---@return string
function M.change(before, after)
  if before == after then return "" end
  if before == "" then return M.whole(after, "add") end
  if after == "" then return M.whole(before, "delete") end
  local old, new = split(before), split(after)
  local head, tail = 0, 0
  local shared = math.min(#old, #new)
  while head < shared and old[head + 1] == new[head + 1] do head = head + 1 end
  while tail < shared - head and old[#old - tail] == new[#new - tail] do tail = tail + 1 end
  local first = math.max(1, head - CONTEXT + 1)
  local after_change = math.min(tail, CONTEXT)
  ---@type string[]
  local body = {}
  for i = first, head do body[#body + 1] = " " .. old[i] end
  for i = head + 1, #old - tail do body[#body + 1] = "-" .. old[i] end
  for i = head + 1, #new - tail do body[#body + 1] = "+" .. new[i] end
  for i = #old - tail + 1, #old - tail + after_change do body[#body + 1] = " " .. old[i] end
  local context = head - first + 1 + after_change
  return ("@@ -%d,%d +%d,%d @@\n"):format(
    first, #old - tail - head + context, first, #new - tail - head + context
  ) .. table.concat(body, "\n")
end

---@param diff string
---@return integer added, integer removed
function M.count(diff)
  local added, removed, inside = 0, 0, false
  for line in diff:gmatch("[^\n]+") do
    local sign = line:sub(1, 1)
    if sign == "@" then
      inside = true
    elseif sign == "+" and (inside or line:sub(1, 4) ~= "+++ ") then
      added = added + 1
    elseif sign == "-" and (inside or line:sub(1, 4) ~= "--- ") then
      removed = removed + 1
    end
  end
  return added, removed
end

---Paths arrive absolute. The full one stays in the expanded output.
---@param path string
---@return string
function M.short(path)
  return path:match("[^/]+/[^/]+/[^/]+$") or path
end

return M
