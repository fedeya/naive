local ui = naive.ui
local syntax = require("naive.syntax")

local function group_rows(rows, indices, target, only_missing)
  local grouped = {}
  for _, row in ipairs(rows) do
    local line = row.line or 1
    row.line = nil
    local bucket = grouped[line]
    if not bucket then
      bucket = {}
      grouped[line] = bucket
    end
    bucket[#bucket + 1] = row
  end
  for idx = 1, #indices do
    local pos = indices[idx]
    if not only_missing or not target[pos] then
      target[pos] = grouped[idx] or { {} }
    end
  end
end

local function highlight_hunks(lines, kinds, languages, bodies, rooms)
  local highlighted = {}
  local i, count = 1, #lines
  while i <= count do
    local lang = languages[i]
    local kind = kinds[i]
    local code = kind == "added" or kind == "removed" or kind == "context"
    local joinable = code and lang ~= "" and not bodies[i]:find("\n", 1, true) and bodies[i]:sub(-1) ~= "\r"
    if not joinable then
      i = i + 1
    else
      local j = i
      local room = bodies[i] ~= "" and rooms[i] or nil
      local old_idx, old_text, has_removed = {}, {}, false
      local new_idx, new_text, has_added = {}, {}, false
      while j <= count do
        local k = kinds[j]
        local c = k == "added" or k == "removed" or k == "context"
        if not c or languages[j] ~= lang or bodies[j]:find("\n", 1, true) or bodies[j]:sub(-1) == "\r" then
          break
        end
        if bodies[j] ~= "" then
          if room == nil then
            room = rooms[j]
          elseif rooms[j] ~= room then
            break
          end
        end
        if k == "removed" then
          has_removed = true
          old_idx[#old_idx + 1] = j
          old_text[#old_text + 1] = bodies[j]
        elseif k == "added" then
          has_added = true
          new_idx[#new_idx + 1] = j
          new_text[#new_text + 1] = bodies[j]
        else
          old_idx[#old_idx + 1] = j
          old_text[#old_text + 1] = bodies[j]
          new_idx[#new_idx + 1] = j
          new_text[#new_text + 1] = bodies[j]
        end
        j = j + 1
      end
      if has_added or not has_removed then
        local rows = naive.syntax.highlight(table.concat(new_text, "\n"), lang, room)
        group_rows(rows, new_idx, highlighted, false)
      end
      if has_removed then
        local rows = naive.syntax.highlight(table.concat(old_text, "\n"), lang, room)
        group_rows(rows, old_idx, highlighted, true)
      end
      i = j
    end
  end
  return highlighted
end

return function(patch, width, opts)
  opts = opts or {}
  local lines = type(patch) == "string" and naive.diff.parse(patch) or patch
  if patch == "" then
    lines = { { text = "", kind = "context" } }
  end
  local digits = 0
  if opts.numbers ~= false then
    for _, line in ipairs(lines) do
      local number = line.new_line or line.old_line
      if number then
        digits = math.max(digits, #tostring(number))
      end
    end
    if not opts.logical and width < digits + 16 then
      digits = 0
    end
  end

  local kinds, languages, gutters, signs, bodies, rooms = {}, {}, {}, {}, {}, {}
  for source, line in ipairs(lines) do
    local kind = line.kind
    local code = kind == "added" or kind == "removed" or kind == "context"
    local path = opts.path or line.path or ""
    local number = line.new_line or line.old_line
    local gutter = ""
    if digits > 0 and number then
      gutter = string.format("%" .. digits .. "d ", number)
    end
    local sign = (opts.logical or width > 1) and code and line.text:match("^[+%- ]") or ""
    kinds[source] = kind
    languages[source] = code and (opts.language or syntax.language(path)) or ""
    gutters[source] = gutter
    signs[source] = sign
    bodies[source] = line.text:sub(#sign + 1)
    if not opts.logical then
      rooms[source] = math.max(1, width - #gutter - #sign)
    end
  end

  local highlighted = highlight_hunks(lines, kinds, languages, bodies, rooms)

  local rows = {}
  for source, line in ipairs(lines) do
    local kind = kinds[source]
    local change = kind == "added" or kind == "removed"
    local background = change and "diff." .. kind or nil
    local code = change or kind == "context"
    local gutter = gutters[source]
    local sign = signs[source]
    local parts = highlighted[source]
    if not parts then
      parts = naive.syntax.highlight(bodies[source], languages[source], rooms[source])
      for _, row in ipairs(parts) do
        row.line = nil
      end
    end
    for part, row in ipairs(parts) do
      local used = #gutter + #sign
      for _, span in ipairs(row) do
        if kind == "file" then
          span.style, span.bold = "info", true
        elseif not code then
          span.style = "muted"
        end
        if background then
          used = used + naive.str.width(span.text)
        end
      end
      if opts.logical then
        row.gutter, row.body = gutter .. sign, bodies[source]
      elseif sign ~= "" then
        table.insert(row, 1, ui.span(part == 1 and sign or " ", background))
      end
      if not opts.logical and gutter ~= "" then
        table.insert(row, 1, ui.span(part == 1 and gutter or string.rep(" ", #gutter), "muted"))
      end
      if background then
        row.background = background
        if not opts.logical and used < width then
          row[#row + 1] = ui.span(string.rep(" ", width - used))
        end
      end
      row.source, row.part, row.last = source, part, part == #parts
      row.kind, row.old_line, row.new_line = kind, line.old_line, line.new_line
      rows[#rows + 1] = row
    end
  end
  return rows
end
