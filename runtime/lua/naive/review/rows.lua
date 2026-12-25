local diff = require("naive.review.diff")
local ui = require("naive.ui")
local compact = require("naive.review.bots")
local span, width, truncate = ui.span, naive.str.width, naive.str.truncate

local function text(value, fallback)
  if type(value) == "string" and value ~= "" then return value end
  return fallback or ""
end

local function list(value)
  return type(value) == "table" and value or {}
end

local function author(user)
  return "@" .. (list(user).login or "ghost")
end

-- Keep the right-hand columns aligned even with wide characters in paths.
local function aligned(cells, left, right)
  local room = cells
  for _, part in ipairs(left) do room = room - width(part.text) end
  for _, part in ipairs(right) do room = room - width(part.text) end
  if room > 0 then
    left[#left + 1] = span(string.rep(" ", room))
    for _, part in ipairs(right) do left[#left + 1] = part end
  end
  return left
end

local function stats(file)
  return { span("+" .. file.additions, "accent"), span("  −" .. file.deletions, "removed") }
end

local function body_rows(item, cells)
  local html = text(item.bodyHTML)
  if html:find("%S") then
    -- GitHub emits disabled form controls for task lists. Keep their state
    -- visible in text, and give disclosure summaries their own line.
    html = html:gsub("<input%s+([^>]+)>", function(attrs)
      if attrs:find('type="checkbox"', 1, true) then
        return attrs:match("%f[%w]checked%f[%W]") and "☑ " or "☐ "
      end
    end)
    html = html:gsub("<summary[^>]*>", "<p><strong>"):gsub("</summary>", "</strong></p>")
    local ok, lines = pcall(ui.html, html, cells)
    if ok then
      local seen = {}
      for i = #lines, 1, -1 do
        local line = lines[i]
        if line.images then
          for j = #line.images, 1, -1 do
            local url = line.images[j]
            if seen[url] then table.remove(line.images, j) end
            seen[url] = true
          end
        end
        local first = line[1]
        if first and not line.background then
          local marker, task = first.text:match("^%* (☑ )(.*)")
          if not marker then marker, task = first.text:match("^%* (☐ )(.*)") end
          if marker then
            first.text = task
            table.insert(line, 1, span(marker, marker == "☑ " and "accent" or "muted"))
          end
        end
      end
      return lines
    end
  end
  local body = text(item.body)
  if not body:gsub("<!%-%-.-%-%->", ""):find("%S") then return {} end
  return ui.markdown(body, cells)
end

local function message(item, cells, emit, guide, label, report)
  local date = text(item.createdAt, text(item.submittedAt)):sub(1, 10)
  local marker = report and (report.open and "  ▾ " or "  ▸ ")
  local left = { span(guide or marker or "    ", "muted"), span(author(item.author), "special", true) }
  if label then left[#left + 1] = span("  " .. label, label == "approved" and "accent" or "muted") end
  emit(aligned(cells, left, { span(date, "muted") }), "author")
  local prefix = guide and "    │  " or "    "
  local available = math.max(1, cells - width(prefix))
  local lines = report and not report.open and ui.markdown(report.preview, available) or body_rows(item, available)
  if report and report.open and report.links then
    for _, line in ipairs(ui.markdown(report.links, available)) do table.insert(lines, line) end
  end
  for i, line in ipairs(lines) do
    if line.images then line.indent = prefix end
    table.insert(line, 1, span(prefix, "muted"))
    emit(line, i)
  end
end

local function location(thread)
  local path = thread.path:gsub("%c", " ")
  local last = tonumber(thread.line) or tonumber(thread.originalLine)
  if not last then return path end
  local first = tonumber(thread.startLine)
  local range = first and first ~= last and (first .. "–") or ""
  return path .. ":" .. range .. last
end

local function discussion(pr, thread, add, cells, hunk)
  local comments = thread.comments.nodes
  local inactive = thread.isResolved or thread.isOutdated
  local key = diff.thread_key(thread, hunk)
  local open = diff.open(pr, key)
  local count = #comments - 1
  local right = {}
  if count > 0 then right[1] = span(count .. (count == 1 and " reply  " or " replies  "), "muted") end
  if thread.isOutdated then right[#right + 1] = span("Outdated", "muted")
  elseif thread.isResolved then right[#right + 1] = span("✓ Resolved", "accent")
  else right[#right + 1] = span("● Open", "warning") end
  local title = hunk and author(list(comments[1]).author) or location(thread)
  local room = cells - 7
  for _, part in ipairs(right) do room = room - width(part.text) end
  local function emit(line, suffix)
    local id = suffix and key .. ":" .. suffix or key
    local item = add(line, nil, id == key and key or nil, id)
    item.thread, item.parent = thread, key
    if hunk then item.file, item.hunk = hunk.position, hunk.key end
    return item
  end
  emit(aligned(cells, {
    span(open and "   ▾ " or "   ▸ ", "muted"),
    span(truncate(title, math.max(1, room), "start"), inactive and "muted" or "info", true),
  }, right))
  if not open then return end
  for i, comment in ipairs(comments) do
    message(comment, cells, function(line, part) emit(line, comment.id .. ":" .. part) end,
      i == 1 and "    ╭  " or "    ├  ")
  end
  local last = { span("    ╰─", "muted") }
  if thread.viewerCanReply then
    last[2], last[3] = span(" r ", "accent", true), span("reply", "muted")
  end
  emit(last, "end").reply = thread.viewerCanReply
end

local function review_status(pr)
  local decision = text(pr.data.reviewDecision):lower():gsub("_", " ")
  local summary = span(decision, "warning")
  if decision == "approved" then summary = span("✓ Approved", "accent")
  elseif decision == "changes requested" then summary = span("Changes requested", "removed")
  elseif decision == "review required" then summary = span("Review required", "warning") end
  return summary
end

local function comments(pr, add, cells)
  local pending, closed = {}, {}
  for _, thread in ipairs(pr.threads or {}) do
    table.insert((thread.isResolved or thread.isOutdated) and closed or pending, thread)
  end
  local label = pr.threads and (#pending .. (#pending == 1 and " open thread" or " open threads")) or "Threads"
  add(aligned(cells, { span("  " .. label, "info", true) }, { review_status(pr) }), nil, nil, "Comments")
  for _, group in ipairs({ pending, closed }) do
    for _, thread in ipairs(group) do discussion(pr, thread, add, cells) end
  end
  if not pr.threads then add("    " .. (pr.errors.threads or "Loading threads…"), "muted") end
  local conversation = {}
  for _, item in ipairs(list(pr.data.comments)) do table.insert(conversation, item) end
  for _, item in ipairs(list(pr.data.reviews)) do
    if text(item.body) ~= "" or item.state ~= "COMMENTED" then table.insert(conversation, item) end
  end
  if #conversation > 0 then
    local function time(item) return text(item.createdAt, text(item.submittedAt)) end
    table.sort(conversation, function(a, b) return time(a) < time(b) end)
    if pr.threads and #pr.threads > 0 then add("") end
    add("   Conversation", "info")
    for index, item in ipairs(conversation) do
      if index > 1 then add("") end
      local label = item.state and item.state:lower():gsub("_", " ")
      local preview, links = compact(list(item.author).login or "", text(item.body), cells - 4)
      local key = preview and "report:" .. (item.id or item.url or index)
      local report = key and { open = diff.open(pr, key), preview = preview, links = links }
      message(item, cells, function(line, part)
        if not key then add(line) return end
        local header = part == "author"
        local row = add(line, nil, header and key or nil, header and key or key .. ":" .. part)
        row.parent = key
      end, nil, label, report)
    end
  elseif pr.threads and #pr.threads == 0 then add("    No comments", "muted") end
end

local function patch_rows(pr, file, hunk, add, cells, anchors)
  local open = diff.open(pr, hunk.key)
  local patch = open and hunk.patch or hunk.patch:match("^[^\n]*")
  local lines = diff.lines(file.filename, patch, math.max(1, cells - 2))
  local old, new = patch:match("^@@ %-(%d+)[^ ]* %+(%d+)")
  old, new = tonumber(old), tonumber(new)
  local discussions
  local function flush()
    if not discussions then return end
    for _, thread in ipairs(discussions) do discussion(pr, thread, add, cells, hunk) end
    discussions = nil
  end
  for index, line in ipairs(lines) do
    -- Defer discussions until the last visual row of a wrapped line.
    if anchors and old and line[1] and line[1].style == "muted" and line[1].text:match("^%s*%d+ ") then
      flush()
      local left, right
      if line.background ~= "diff.added" then left, old = anchors["LEFT" .. old], old + 1 end
      if line.background ~= "diff.removed" then right, new = anchors["RIGHT" .. new], new + 1 end
      discussions = left or right
      if left and right then
        for _, thread in ipairs(right) do table.insert(discussions, thread) end
      end
    end
    local first = index == 1
    table.insert(line, 1, span(first and (open and "▾ " or "▸ ") or "  ", "muted"))
    local id = first and hunk.key or "patch:" .. index .. ":" .. hunk.key
    local row = add(line, nil, first and hunk.key or nil, id)
    row.parent, row.file, row.hunk = hunk.key, hunk.position, hunk.key
    row.discussions = discussions
  end
  flush()
end

local function files(pr, add, cells)
  if not pr.files then return add("    " .. (pr.errors.files or "Loading files…"), "muted") end
  local anchors = {}
  for _, thread in ipairs(pr.threads or {}) do
    if not thread.isOutdated then
      local path = thread.path
      local key = type(thread.line) == "number" and thread.diffSide .. thread.line or "file"
      anchors[path] = anchors[path] or {}
      anchors[path][key] = anchors[path][key] or {}
      table.insert(anchors[path][key], thread)
    end
  end
  for position, file in ipairs(pr.files) do
    local path = file.filename
    local expanded = diff.open(pr, file.key)
    local changes = stats(file)
    local room = math.max(1, cells - width(changes[1].text .. changes[2].text) - 7)
    local label = truncate(path:gsub("%c", " "), room, "start")
    local dir, name = label:match("^(.-)([^/]+)$")
    local header = add(aligned(cells, {
      span(expanded and "   ▾  " or "   ▸  ", expanded and "accent" or "muted"),
      span(dir or "", "muted"), span(name or label, expanded and "accent" or "text", expanded),
    }, changes), nil, file.key)
    header.file, header.discussions = position, anchors[path] and anchors[path].file
    if expanded then
      if #file.hunks == 0 then add("    No patch available · open on GitHub", "muted") end
      for _, hunk in ipairs(file.hunks) do
        patch_rows(pr, file, hunk, add, cells, anchors[path])
      end
    end
  end
  if #pr.files < pr.data.changedFiles then add("    More files on GitHub", "warning") end
end

return function(pr, columns)
  local items, data, illustrated = {}, pr.data, false
  local cells = math.max(1, columns - 4)
  local function add(line, style, fold, id)
    if type(line) == "string" then line = { span(line:gsub("%c", " "), style) } end
    if line.images then illustrated = true end
    table.insert(line, 1, span(" "))
    local item = { id = id or fold or #items + 1, line = line, fold = fold }
    items[#items + 1] = item
    return item
  end
  if not data then
    add(pr.error and "Could not load pull request" or "Loading pull request…", "muted")
    if pr.error then
      for _, line in ipairs(ui.markdown(pr.error, cells)) do add(line) end
    end
    return items
  end
  if pr.tab == "Diff" then
    local open = pr.expanded.Changes
    add(aligned(cells, {
      span(open and "▾ " or "▸ ", "muted"), span("Files", "info", true),
      span(" (" .. data.changedFiles .. ")", "muted"),
    }, stats(data)), nil, "Changes")
    if open then files(pr, add, cells) end
  elseif pr.tab == "Comments" then
    comments(pr, add, cells)
  elseif pr.tab == "Checks" then
    add(aligned(cells, { span("  CI results", "info", true) }, { pr.checks.summary }), nil, nil, "Checks")
    for _, line in ipairs(pr.checks.lines) do add({ table.unpack(line) }) end
  else
    for index, line in ipairs(ui.markdown(data.title, cells)) do
      for _, part in ipairs(line) do part.bold = true end
      add(line, nil, nil, index == 1 and "Overview" or nil)
    end
    add(aligned(cells, {
      span(author(data.author) .. "  ", "muted"), span(data.headRefName, "special"),
      span(" → ", "muted"), span(data.baseRefName, "info"),
    }, { span(data.headRefOid:sub(1, 7), "muted") }))
    local changes = stats(data)
    table.insert(changes, 1, span(data.changedFiles .. (data.changedFiles == 1 and " file  " or " files  "), "muted"))
    add(aligned(cells, changes, { review_status(pr) }))
    add("")
    local lines = body_rows(data, cells)
    if #lines == 0 then add("No description.", "muted") end
    for _, line in ipairs(lines) do add(line) end
  end
  return illustrated and pr.gallery and pr.gallery.insert(items, cells) or items
end
