local ui = naive.ui
local syntax = require("naive.syntax")

local function next_cluster(text, start, len)
  local stop = utf8.offset(text, 2, start) or (len + 1)
  while stop <= len do
    local after = utf8.offset(text, 2, stop) or (len + 1)
    local piece = text:sub(stop, after - 1)
    if piece == "\u{200d}" then
      stop = utf8.offset(text, 2, after) or (len + 1)
    elseif naive.str.width(piece) == 0 then
      stop = after
    else
      break
    end
  end
  return stop
end

local function wrap_spans(spans, room)
  local total = 0
  for _, span in ipairs(spans) do
    total = total + naive.str.width(span.text)
  end
  if total <= room then
    return { spans }
  end
  local rows, current, used = {}, {}, 0
  local function flush()
    rows[#rows + 1] = current
    current, used = {}, 0
  end
  local function push(span, text)
    if text == "" then return end
    current[#current + 1] = {
      text = text,
      style = span.style,
      bold = span.bold,
      italic = span.italic,
    }
  end
  for _, span in ipairs(spans) do
    local text = span.text
    local width = naive.str.width(text)
    if used + width <= room then
      current[#current + 1] = span
      used = used + width
    else
      local start, len = 1, #text
      while start <= len do
        local stop = next_cluster(text, start, len)
        local cw = naive.str.width(text:sub(start, stop - 1))
        if used > 0 and used + cw > room then
          flush()
        end
        local chunk_start = start
        used = used + cw
        start = stop
        while start <= len do
          local after = next_cluster(text, start, len)
          local ncw = naive.str.width(text:sub(start, after - 1))
          if used + ncw > room then
            break
          end
          used = used + ncw
          start = after
        end
        push(span, text:sub(chunk_start, start - 1))
        if start <= len then
          flush()
        end
      end
    end
  end
  if #current > 0 or #rows == 0 then
    rows[#rows + 1] = current
  end
  return rows
end

local function highlight_hunks(lines, kinds, languages, bodies)
  local logical = {}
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
      local old_idx, old_text, has_removed = {}, {}, false
      local new_idx, new_text, has_added = {}, {}, false
      while j <= count do
        local k = kinds[j]
        local c = k == "added" or k == "removed" or k == "context"
        if not c or languages[j] ~= lang or bodies[j]:find("\n", 1, true) or bodies[j]:sub(-1) == "\r" then
          break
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
        local rows = naive.syntax.highlight(table.concat(new_text, "\n"), lang)
        for idx = 1, #new_idx do
          logical[new_idx[idx]] = rows[idx] or {}
        end
      end
      if has_removed then
        local rows = naive.syntax.highlight(table.concat(old_text, "\n"), lang)
        for idx = 1, #old_idx do
          local pos = old_idx[idx]
          if not logical[pos] then
            logical[pos] = rows[idx] or {}
          end
        end
      end
      i = j
    end
  end
  return logical
end

return function(patch, width, opts)
  opts = opts or {}
  local lines = type(patch) == "string" and naive.diff.parse(patch) or patch
  if patch == "" then lines = { { text = "", kind = "context" } } end
  local digits = 0
  if opts.numbers ~= false then
    for _, line in ipairs(lines) do
      local number = line.new_line or line.old_line
      if number then digits = math.max(digits, #tostring(number)) end
    end
    if not opts.logical and width < digits + 16 then digits = 0 end
  end

  local kinds, languages, signs, bodies = {}, {}, {}, {}
  for source, line in ipairs(lines) do
    local kind = line.kind
    local code = kind == "added" or kind == "removed" or kind == "context"
    local path = opts.path or line.path or ""
    local sign = (opts.logical or width > 1) and code and line.text:match("^[+%- ]") or ""
    kinds[source] = kind
    languages[source] = code and (opts.language or syntax.language(path)) or ""
    signs[source] = sign
    bodies[source] = line.text:sub(#sign + 1)
  end

  local logical = highlight_hunks(lines, kinds, languages, bodies)

  local rows = {}
  for source, line in ipairs(lines) do
    local kind = kinds[source]
    local change = kind == "added" or kind == "removed"
    local background = change and "diff." .. kind or nil
    local code = change or kind == "context"
    local number = line.new_line or line.old_line
    local gutter = ""
    if digits > 0 and number then
      gutter = string.format("%" .. digits .. "d ", number)
    end
    local sign = signs[source]
    local room
    if not opts.logical then room = math.max(1, width - #gutter - #sign) end
    local parts
    if logical[source] then
      parts = opts.logical and { logical[source] } or wrap_spans(logical[source], room)
    else
      parts = naive.syntax.highlight(bodies[source], languages[source], room)
    end
    for part, row in ipairs(parts) do
      local used = #gutter + #sign
      for _, span in ipairs(row) do
        if kind == "file" then span.style, span.bold = "info", true
        elseif not code then span.style = "muted" end
        if background then used = used + naive.str.width(span.text) end
      end
      if opts.logical then
        row.gutter, row.body = gutter .. sign, bodies[source]
      elseif sign ~= "" then table.insert(row, 1, ui.span(part == 1 and sign or " ", background)) end
      if not opts.logical and gutter ~= "" then
        table.insert(row, 1, ui.span(part == 1 and gutter or string.rep(" ", #gutter), "muted"))
      end
      if background then
        row.background = background
        if not opts.logical and used < width then row[#row + 1] = ui.span(string.rep(" ", width - used)) end
      end
      row.source, row.part, row.last = source, part, part == #parts
      row.kind, row.old_line, row.new_line = kind, line.old_line, line.new_line
      rows[#rows + 1] = row
    end
  end
  return rows
end
