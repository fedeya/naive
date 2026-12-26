local M = {}

-- Turn displayed rows into text. Padding exists for the layout, so remove
-- what every row shares. A string is source text and keeps its indentation.
---@param rows Naive.Lines
---@return string
function M.plain(rows)
  local lines, padding = {}, nil
  for i, row in ipairs(rows) do
    if type(row) == "string" then
      lines[i] = row
    else
      local parts = {}
      for _, part in ipairs(row) do parts[#parts + 1] = part.text end
      lines[i] = table.concat(parts):gsub("%s+$", "")
      if lines[i] ~= "" then
        local indent = #lines[i]:match("^ *")
        padding = math.min(padding or indent, indent)
      end
    end
  end
  for i, row in ipairs(rows) do
    if type(row) ~= "string" then lines[i] = lines[i]:sub((padding or 0) + 1) end
  end
  return table.concat(lines, "\n")
end

local function rendered(spec, items, width)
  local rows = {}
  for _, item in ipairs(items) do
    local value = spec.render(item, { width = width, focused = false, selected = false, active = false, marked = false })
    if type(value) == "string" then value = { value } end
    for i = 1, math.min(#value, spec.row_height or 1) do
      local row = value[i]
      rows[#rows + 1] = type(row) == "string" and { { text = row } } or row
    end
  end
  return M.plain(rows)
end

---@param mounted fun(key: string): Naive.List?, integer?, table?
function M.new(mounted)
  ---@param name? string
  ---@return Naive.ListSelection?
  return function(name)
    local at = naive.ui.cursor(name)
    if not at or not at.list then return end
    local key = at.list
    local spec, _, token = mounted(key)
    if not spec then return end
    local cursor, anchor
    for i, item in ipairs(spec.items) do
      if item.id == at.id then cursor = i end
      if at.anchor ~= nil and item.id == at.anchor then anchor = i end
    end
    if not cursor then return end
    local first, last = math.min(cursor, anchor or cursor), math.max(cursor, anchor or cursor)
    return {
      list = key, cursor = cursor, anchor = anchor,
      -- The sequence may also be a ui.buffer with local action closures.
      all = table.move(spec.items, 1, #spec.items, 1, {}),
      items = table.move(spec.items, first, last, 1, {}),
      text = function(items)
        local current, width, scene = mounted(key)
        if not current or scene ~= token then return nil end
        if current.copy then return current.copy(items) end
        return rendered(current, items, width)
      end,
    }
  end
end

return M
