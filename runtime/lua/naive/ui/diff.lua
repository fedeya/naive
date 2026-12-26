-- Presentation only. A wrapped line keeps both coordinates and its source
-- index even if a plugin hides the gutter or replaces every highlight.
local ui = naive.ui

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

  local rows = {}
  for source, line in ipairs(lines) do
    local kind = line.kind
    local change = kind == "added" or kind == "removed"
    local background = change and "diff." .. kind or nil
    local code = change or kind == "context"
    local path = opts.path or line.path or ""
    local language = code and (opts.language or path:match("%.([^./]+)$")) or ""
    local number = line.new_line or line.old_line
    local gutter = ""
    if digits > 0 and number then
      gutter = string.format("%" .. digits .. "d ", number)
    end
    local sign = (opts.logical or width > 1) and code and line.text:match("^[+%- ]") or ""
    local room
    if not opts.logical then room = math.max(1, width - #gutter - #sign) end
    local parts = naive.syntax.highlight(line.text:sub(#sign + 1), language, room)
    for part, row in ipairs(parts) do
      local used = #gutter + #sign
      for _, span in ipairs(row) do
        if kind == "file" then span.style, span.bold = "info", true
        elseif not code then span.style = "muted" end
        if background then used = used + naive.str.width(span.text) end
      end
      if opts.logical then
        row.gutter, row.body = gutter .. sign, line.text:sub(#sign + 1)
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
