local ui = require("naive.ui")

local function diagnostic(err)
  local ok, reason = pcall(tostring, err)
  local message = ok and reason:match("^[^\r\n]*"):gsub("^.-:%d+: ", "")
  if not message or message == "" or not utf8.len(message) then
    message = "Invalid transcript item"
  end
  return { id = "error", text = "Lua · " .. message, style = "warning" }
end

local function lines(text, style)
  if type(text) == "table" then
    return text
  end
  local result = {}
  for line in (text:gsub("\r", "") .. "\n"):gmatch("(.-)\n") do
    result[#result + 1] = { ui.span(line, style) }
  end
  return result
end

local function prompt_links(row, actions)
  if not actions or #actions == 0 then
    return
  end
  local start, i = 1, 1
  for _, line in ipairs(row.lines) do
    local source = line.spans[1].text
    local finish = start + #source
    local spans, at = {}, start
    local function part(stop, action)
      if stop <= at then
        return
      end
      local span = ui.span(source:sub(at - start + 1, stop - start), "text")
      if action then
        span.action, span.underline = action.value, action.underline
      end
      spans[#spans + 1] = span
      at = stop
    end
    while actions[i] and actions[i].first < finish do
      local a = actions[i]
      part(a.first)
      part(math.min(finish, a.last + 1), a)
      if a.last >= finish then
        break
      end
      i = i + 1
    end
    part(finish)
    if #spans > 0 then
      line.spans = spans
    end
    start = finish + 1
  end
end

local function single_line(line, clip, marker)
  if type(line) == "string" then
    line = { ui.span(line) }
  end
  local spans = {}
  for i, span in ipairs(line) do
    local value = span.text:gsub("%c", " ")
    if marker and i == 1 and value:sub(1, #marker) == marker then
      value = value:sub(#marker + 1)
    end
    local part = { text = value, style = span.style, bold = span.bold, italic = span.italic }
    spans[i] = part
    if clip then
      part.text = naive.str.truncate(value, clip)
      clip = clip - naive.str.width(part.text)
      if clip <= 0 or part.text ~= value then
        break
      end
    end
  end
  return spans
end

local function prepend(line, first, rest)
  local prefix = line.prefix or {}
  if prefix.text then
    prefix = { prefix }
  end
  local continuation = line.continuation or {}
  if continuation.text then
    continuation = { continuation }
  end
  if #continuation == 0 and #prefix > 0 then
    local width = 0
    for _, span in ipairs(prefix) do
      width = width + naive.str.width(span.display or span.text)
    end
    continuation = { ui.span((" "):rep(width)) }
  end
  table.insert(prefix, 1, first)
  line.prefix = prefix
  table.insert(continuation, 1, rest)
  line.continuation = continuation
end

local function guided(line, style, last)
  prepend(line, ui.span(last and " ╰ " or " │ ", style), ui.span(" │ ", style))
end

local function formatted(key, parent, body, style, guide, format, language, clip, actions)
  local code = format == "diff" or format == "search" or format == "code" or format == "shell"
  local row = { id = key, parent = parent, foldable = false, lines = {}, wrap_words = not code }
  if format == "diff" then
    body = ui.diff(body, nil, { logical = true })
  elseif format == "search" then
    body = naive.syntax.search(body)
  elseif format == "code" then
    assert(language == nil or type(language) == "string", "Expected a language name")
    body = naive.syntax.highlight(body, language or "")
  elseif format == "shell" then
    body = naive.syntax.shell(body)
  elseif format == "markdown" then
    body = ui.markdown(body, nil, { logical = true, actions = actions })
  end
  local content = lines(body, style)
  for n, line in ipairs(content) do
    if type(line) == "string" then
      line = { ui.span(line, style) }
    end
    local source = {
      id = tostring(n),
      spans = line.body and line.body:find("\t", 1, true) and { ui.span(line.body) } or line,
      prefix = line.prefix_spans,
      continuation = line.continuation_span or (line.continuation and ui.span(line.continuation, "muted")),
      fill = line.rule and ui.span("─", "muted"),
      background = line.background or (code and "code" or nil),
      padding = format == "markdown" and line.background ~= nil,
      wrap_words = not code and not line.background,
    }
    if line.gutter and #line.gutter > 0 then
      local number, sign = line.gutter:match("^(%s*%d+ )(.*)$")
      if number then
        prepend(source, ui.span(number, "muted"), ui.span(string.rep(" ", #number)))
      else
        sign = line.gutter
      end
      if sign ~= "" then
        table.insert(source.spans, 1, ui.span(sign, line.background))
      end
    end
    if guide then
      guided(source, guide, n == #content)
    end
    if clip then
      source.spans = single_line(source.spans, math.max(1, clip - (guide and 3 or 0)))
    end
    row.lines[n] = source
  end
  if #row.lines == 0 then
    row.lines[1] = { id = "1", text = "" }
  end
  return row
end

local function preview_tail(item)
  local chunks = item.chunks
  local tail = ""
  for i = #chunks, 1, -1 do
    tail = chunks[i]:sub(-(1024 - #tail)) .. tail
    if #tail == 1024 then
      break
    end
  end
  return tail:gsub("^[\128-\191]+", ""):gsub("%s+$", "")
end

local preview_lines = 16
local patches = setmetatable({}, { __mode = "k" })

local function patch_head(chunks, width)
  local limit = math.max(1024, width * preview_lines * 4)
  local parts, lines = {}, 0
  for i, chunk in ipairs(chunks) do
    local at = 1
    while true do
      local stop = chunk:find("\n", at, true)
      if not stop or stop > limit then
        break
      end
      lines, at = lines + 1, stop + 1
      if lines == preview_lines then
        parts[i] = chunk:sub(1, stop)
        return table.concat(parts)
      end
    end
    if #chunk > limit then
      parts[i] = chunk:sub(1, utf8.offset(chunk, 0, limit + 1) - 1)
      break
    end
    parts[i] = chunk
    limit = limit - #chunk
  end
  return table.concat(parts)
end

local function patch_preview(item, width, sizes)
  local chunks = item.chunks
  local cache = patches[chunks]
  if not cache then
    cache = { count = 0, breaks = 0 }
    patches[chunks] = cache
  end
  if
    cache.revision ~= item.revision
    or cache.sizes ~= sizes
    or cache.status ~= item.status
    or cache.count ~= #chunks
  then
    for i = cache.count + 1, #chunks do
      for _ in chunks[i]:gmatch("\n") do
        cache.breaks = cache.breaks + 1
      end
    end
    cache.count, cache.revision, cache.status, cache.sizes = #chunks, item.revision, item.status, sizes
    cache.rows = {}
  end
  if cache.rows[width] then
    return cache.rows[width]
  end
  local running = item.status == "running"
  local diff = ui.diff(running and patch_head(chunks, width) or preview_tail(item), width)
  local rows = {}
  local first = running and 1 or math.max(1, #diff - 1)
  local last = running and math.min(preview_lines, #diff) or #diff
  for i = first, last do
    local line = diff[i]
    rows[#rows + 1] = {
      id = "preview" .. i,
      spans = line,
      background = line.background or "code",
      wrap_words = false,
    }
  end
  if running and diff[last] then
    local total = cache.breaks + (chunks[#chunks]:sub(-1) == "\n" and 0 or 1)
    local more = total - diff[last].source + (diff[last].last and 0 or 1)
    if more > 0 then
      rows[#rows + 1] =
        { id = "more", text = ("… %d more line%s"):format(more, more == 1 and "" or "s"), style = "muted" }
    end
  end
  cache.rows[width] = rows
  return rows
end

local function preview(header, item, width, format, language, sizes)
  if item.bytes == 0 then
    return
  end
  if format == "diff" then
    local rows = patch_preview(item, width, sizes)
    table.move(rows, 1, #rows, #header.lines + 1, header.lines)
    return
  end
  local tail = preview_tail(item)
  if tail == "" then
    return
  end
  local room = math.max(1, width - 3)
  local thinking = item.kind == "thinking"
  local rows
  if thinking or format == "code" then
    rows = naive.syntax.highlight(tail, language or "", room)
  else
    rows = naive.syntax.shell(tail, room)
  end
  for i = math.max(1, #rows - 1), #rows do
    if thinking then
      for _, span in ipairs(rows[i]) do
        span.style = "muted"
      end
    end
    local line = { id = "preview" .. i, spans = rows[i], wrap_words = false }
    if not thinking then
      line.background = "code"
    end
    guided(line, "muted", i == #rows)
    header.lines[#header.lines + 1] = line
  end
end

return {
  diagnostic = diagnostic,
  lines = lines,
  prompt_links = prompt_links,
  single_line = single_line,
  prepend = prepend,
  guided = guided,
  formatted = formatted,
  preview = preview,
}
