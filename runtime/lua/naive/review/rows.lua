local diff = require("naive.review.diff")
local order = require("naive.review.order")
local ui = require("naive.ui")
local checks = require("naive.review.checks")
local timestamp = require("naive.timestamp")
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

local function decorate(lines, cells)
  for _, line in ipairs(lines) do
    if line.background == "code" then
      line.background = "review.code"
    elseif line.heading and line.heading < 3 then
      local room = cells
      for _, part in ipairs(line) do room = room - width(part.text) end
      line.background = "review.heading"
      line[#line + 1] = span(string.rep(" ", math.max(0, room)))
    end
  end
  return lines
end

local function body_rows(item, cells)
  local html = text(item.bodyHTML)
  if html:find("%S") then
    local lines, seen = ui.html(html, cells), {}
    for i = #lines, 1, -1 do
      local images = lines[i].images or {}
      for j = #images, 1, -1 do
        local url = images[j]
        if seen[url] then table.remove(images, j) end
        seen[url] = true
      end
    end
    return decorate(lines, cells)
  end
  local body = text(item.body)
  if not body:gsub("<!%-%-.-%-%->", ""):find("%S") then return {} end
  return decorate(ui.markdown(body, cells), cells)
end

local function posted(item)
  return timestamp(item.createdAt) or timestamp(item.submittedAt)
end

local function ago(at)
  if not at then return "" end
  local seconds = math.floor(os.time() - at)
  if seconds < 60 then return "just now" end
  if seconds < 3600 then return seconds // 60 .. "m ago" end
  if seconds < 86400 then return seconds // 3600 .. "h ago" end
  if seconds < 604800 then return seconds // 86400 .. "d ago" end
  if seconds < 2592000 then return seconds // 604800 .. "w ago" end
  if seconds < 31536000 then return seconds // 2592000 .. "mo ago" end
  return seconds // 31536000 .. "y ago"
end

local function byline(data, add, cells)
  local created = timestamp(data.createdAt)
  local name = author(data.author)
  local opened = created and " opened " .. ago(created) or ""
  local line = { span(truncate(name, math.max(1, cells - width(opened))), "special", true), span(opened, "muted") }
  local label, at = "Updated", timestamp(data.updatedAt)
  if data.state == "MERGED" then label, at = "Merged", timestamp(data.mergedAt)
  elseif data.state == "CLOSED" then label, at = "Closed", timestamp(data.closedAt)
  elseif at == created then at = nil end
  if not at then return add(line) end
  local event = label .. " " .. ago(at)
  if width(name .. opened .. event) + 2 <= cells then
    add(aligned(cells, line, { span(event, "muted") }))
  else
    add(line)
    add(event, "muted")
  end
end

local function heading(cells, marker, title, label, age, detail, side)
  local room = cells - width(marker .. age) - 1
  if label and room - width(label.text) < 6 then label = nil end
  if label then room = room - width(label.text) - 2 end
  local left = { span(marker, "muted"), span(truncate(title.text, math.max(1, room), side), title.style, true) }
  if label then
    left[#left + 1] = span("  ")
    left[#left + 1] = label
  end
  if detail and width(title.text .. detail) <= room then left[#left + 1] = span(detail, "muted") end
  return aligned(cells, left, { span(age, "muted") })
end

local function body(lines, prefix, emit)
  for i, line in ipairs(lines) do
    if line.images or line.cells then line.indent = prefix end
    table.insert(line, 1, span(prefix, "muted"))
    emit(line, i)
  end
end

local function comment(item, key, at, buffer, cells)
  local prefix = " │  "
  local available = math.max(1, cells - width(prefix))
  local preview, links = compact(list(item.author).login or "", text(item.body), available)
  local report = "report:" .. key
  local full = preview and buffer:open(report)
  local label = span("Comment", "muted")
  if item.state == "APPROVED" then label = span("✓ Approved", "accent")
  elseif item.state == "CHANGES_REQUESTED" then label = span(cells < 42 and "Changes" or "Changes requested", "removed")
  elseif item.state then label = span(item.state:lower():gsub("_", " "), "info")
  elseif preview then label = span(full and "Full comment" or "Summary", "info") end
  local open = buffer:open(key)
  local lines = open and (preview and not full and ui.markdown(preview, available) or body_rows(item, available))
  local empty = open and #lines == 0 and not preview
  local marker = empty and " •  " or open and " ▾  " or " ▸  "
  local header = heading(cells, marker, span(author(item.author), "special"), label, ago(at))
  header.background = "surface"
  if empty then return buffer:line(header, { id = key }) end
  buffer:fold(key, header, function()
    local function switch_report()
      local action = full and "Show summary" or "Show full comment"
      buffer:line({ span(full and prefix or " ╰─ ", "muted"), span(action, "info", true) }, { id = report, report = true })
    end
    if full then switch_report() end
    if full and links then
      for _, line in ipairs(ui.markdown(links, available)) do table.insert(lines, line) end
    end
    body(lines, prefix, function(line, i) buffer:line(line, { id = key .. ":" .. i }) end)
    if preview and not full then switch_report() end
  end)
end

local function location(thread)
  local path = thread.path:gsub("%c", " ")
  local last = tonumber(thread.line) or tonumber(thread.originalLine)
  if not last then return path end
  local first = tonumber(thread.startLine)
  local range = first and first ~= last and (first .. "–") or ""
  return path .. ":" .. range .. last
end

local function discussion(thread, add, cells, buffer, hunk)
  local comments = thread.comments.nodes
  local inactive = thread.isResolved or thread.isOutdated
  local key = diff.thread_key(thread, hunk)
  local open = buffer:open(key)
  local count = #comments - 1
  local short = not hunk and not open and cells < 42
  local label = span(short and "●" or "● Open", "warning")
  if thread.isOutdated then label = span(short and "Old" or "Outdated", "muted")
  elseif thread.isResolved then label = span(short and "✓" or "✓ Resolved", "accent") end
  local name = author(list(comments[1]).author)
  local title = span(hunk and name or location(thread), inactive and "muted" or "info")
  local replies = count > 0 and ("  ·  " .. count .. (count == 1 and " reply" or " replies")) or ""
  local detail = (not open and not hunk and "  " .. name or "") .. replies
  local age = ago(posted(comments[#comments] or {}))
  if open and not hunk then
    if count == 0 or cells < 46 then age = ""
    elseif age ~= "" then age = "Last reply " .. age end
  end
  local function emit(line, suffix)
    local id = suffix and key .. ":" .. suffix or key
    local item = add(line, nil, id == key and key or nil, id)
    item.thread, item.parent = thread, key
    if hunk then item.file, item.hunk = hunk.position, hunk.key end
    return item
  end
  local side = not hunk and "start" or nil
  local header = heading(cells, open and " ▾  " or " ▸  ", title, label, age, detail, side)
  header.background = "surface"
  emit(header)
  if not open then return end
  local prefix = " │  "
  for i, comment in ipairs(comments) do
    local by = span(author(comment.author), "special")
    emit(heading(cells, i == 1 and " ╭─ " or " ├─ ", by, nil, ago(posted(comment))), comment.id .. ":author")
    body(body_rows(comment, math.max(1, cells - width(prefix))), prefix, function(line, part)
      emit(line, comment.id .. ":" .. part)
    end)
  end
  local last = { span(" ╰─", "muted") }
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

local function merge_status(data)
  if data.state ~= "OPEN" then return end
  local base = text(data.baseRefName, "the base")
  if data.mergeable == "CONFLICTING" then return span("✗ Conflicts with " .. base, "removed") end
  if data.mergeable == "MERGEABLE" then return span("✓ No conflicts with " .. base, "accent") end
  if data.mergeable == "UNKNOWN" then return span("◷ Checking conflicts with " .. base, "muted") end
end

local function stack(pr, add, cells)
  local entries = pr.stack and pr.stack.entries or {}
  if #entries < 2 and not (pr.stack and pr.stack.number) then return end
  local position = 0
  for index, entry in ipairs(entries) do
    if entry.current then position = index end
  end
  add("")
  add(aligned(cells, {
    span(pr.stack.number and "GitHub stack #" .. pr.stack.number or "PR chain", "info", true), span(" on " .. text(pr.stack.base, "the base"), "muted"),
  }, { span(position .. " of " .. #entries .. (pr.stack.more and "+" or ""), "muted") }), nil, nil, "Stack")
  for _, entry in ipairs(entries) do
    local right = {}
    if entry.mergeable == "CONFLICTING" then right[1] = span("  ✗ Conflicts", "removed")
    elseif entry.isDraft then right[1] = span("  Draft", "muted") end
    local label = "#" .. entry.number .. " "
    local room = cells - width(label) - 3 - (right[1] and width(right[1].text) or 0)
    local title = truncate(text(entry.title):gsub("%c", " "), math.max(1, room))
    local row = add(aligned(cells, {
      span(entry.current and "● " or "  ", "accent"),
      span(label, entry.current and "accent" or "special", entry.current),
      span(title, entry.current and "text" or "muted"),
    }, right), nil, nil, "stack:" .. entry.number)
    if not entry.current then row.url = "https://github.com/" .. pr.repo .. "/pull/" .. entry.number end
  end
  if pr.stack.more then add("  More on GitHub", "warning") end
end

local function comments(pr, add, cells, buffer)
  local entries, pending = {}, 0
  local function push(item, at, thread)
    entries[#entries + 1] = { item = item, at = at, thread = thread, index = #entries + 1 }
  end
  for _, thread in ipairs(pr.threads or {}) do
    if not thread.isResolved and not thread.isOutdated then pending = pending + 1 end
    local nodes = thread.comments.nodes
    push(thread, posted(nodes[#nodes] or {}), true)
  end
  for _, item in ipairs(list(pr.data.comments)) do push(item, posted(item)) end
  for _, item in ipairs(list(pr.data.reviews)) do
    if text(item.body) ~= "" or item.state ~= "COMMENTED" then push(item, posted(item)) end
  end
  table.sort(entries, function(a, b)
    if a.at == b.at then return a.index < b.index end
    return (a.at or -math.huge) > (b.at or -math.huge)
  end)
  local label = pending .. (pending == 1 and " open thread" or " open threads")
  local left = { span(" Newest first", "info", true) }
  if pr.threads and cells >= 18 + #label then left[#left + 1] = span("  ·  " .. label, "muted") end
  add(aligned(cells, left, { review_status(pr) }), nil, nil, "Comments")
  if not pr.threads then add("    " .. (pr.errors.threads or "Loading threads…"), "muted")
  elseif #entries == 0 then add("    No comments", "muted") end
  for i, entry in ipairs(entries) do
    if i > 1 and not buffer[#buffer].fold then add("") end
    if entry.thread then discussion(entry.item, add, cells, buffer)
    else comment(entry.item, "comment:" .. (entry.item.id or entry.index), entry.at, buffer, cells) end
  end
end

local function attach(buffer, row, threads)
  row.discussions = threads
  for _, thread in ipairs(threads or {}) do buffer:mark(thread.id, row) end
end

local function patch_rows(file, hunk, add, cells, anchors, buffer)
  local open = buffer:open(hunk.key)
  local lines = ui.diff(open and hunk.lines or { hunk.lines[1] }, math.max(1, cells - 2), { path = file.filename })
  local discussions
  for index, line in ipairs(lines) do
    local first = index == 1
    table.insert(line, 1, span(first and (open and "▾ " or "▸ ") or "  ", "muted"))
    local id = first and hunk.key or "patch:" .. line.source .. ":" .. hunk.key
    if line.part > 1 then id = id .. ":wrap:" .. line.part end
    local row = add(line, nil, first and hunk.key or nil, id)
    row.parent, row.file, row.hunk = hunk.key, hunk.position, hunk.key
    row.source = hunk.lines[line.source]
    if anchors and line.part == 1 then
      local left = line.old_line and anchors["LEFT" .. line.old_line]
      local right = line.new_line and anchors["RIGHT" .. line.new_line]
      discussions = left or right
      if left and right then
        discussions = { table.unpack(left) }
        for _, thread in ipairs(right) do discussions[#discussions + 1] = thread end
      end
      attach(buffer, row, discussions)
    else
      row.discussions = discussions
    end
    if line.last and discussions then
      for _, thread in ipairs(discussions) do discussion(thread, add, cells, buffer, hunk) end
    end
  end
end

local function wrap(value, cells)
  local lines = {}
  for word in value:gmatch("%S+") do
    local joined = lines[1] and lines[#lines] .. " " .. word
    if joined and width(joined) <= cells then lines[#lines] = joined
    else lines[#lines + 1] = truncate(word, cells) end
  end
  return lines
end

local function files(pr, add, cells, buffer)
  if not pr.files then return add("    " .. (pr.errors.files or "Loading files…"), "muted") end
  if order.shown(pr) and pr.guide.partial then add("   The agent saw only part of this diff", "muted", nil, "order") end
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
  local function file_rows(position)
    local file = pr.files[position]
    local path = file.filename
    local expanded = buffer:open(file.key)
    local changes = stats(file)
    local room = math.max(1, cells - width(changes[1].text .. changes[2].text) - 7)
    local label = truncate(path:gsub("%c", " "), room, "start")
    local dir, name = label:match("^(.-)([^/]+)$")
    local header = buffer:fold(file.key, aligned(cells, {
      span(expanded and "   ▾  " or "   ▸  ", expanded and "accent" or "muted"),
      span(dir or "", "muted"), span(name or label, expanded and "accent" or "text", expanded),
    }, changes), function()
      if #file.hunks == 0 then add("    No patch available · open on GitHub", "muted") end
      for _, hunk in ipairs(file.hunks) do
        patch_rows(file, hunk, add, cells, anchors[path], buffer)
      end
    end)
    header.file = position
    attach(buffer, header, anchors[path] and anchors[path].file)
  end
  local steps = order.shown(pr)
  for index, step in ipairs(steps or {}) do
    local key = order.key(index)
    local prefix = (buffer:open(key) and " ▾ " or " ▸ ") .. index .. "  "
    local lines = wrap(step.title, math.max(1, cells - width(prefix)))
    local function title(row) row.step, row.file = index, step.files[1] end
    local function rest()
      for i = 2, #lines do
        local row = add({ span(string.rep(" ", width(prefix))), span(lines[i], "info", true) }, nil, nil, key .. ":" .. i)
        title(row)
        row.parent = key
      end
    end
    title(buffer:fold(key, { span(prefix, "accent"), span(lines[1], "info", true) }, function()
      rest()
      for _, position in ipairs(step.files) do file_rows(position) end
    end))
    if not buffer:open(key) then rest() end
  end
  if not steps then
    for position in ipairs(pr.files) do file_rows(position) end
  end
  if #pr.files < pr.data.changedFiles then add("    More files on GitHub", "warning") end
end

local function commits(pr, add, cells, buffer)
  add({ span("Commits", "info", true), span("   Enter toggles diff", "muted") }, nil, nil, "Commits")
  if not pr.commits then return add(pr.errors.commits or "Loading commits…", "muted") end
  if #pr.commits == 0 then return add("No commits", "muted") end
  for _, commit in ipairs(pr.commits) do
    local oid = commit.oid
    local open = pr.commit == oid
    local label = (open and "▾ " or "▸ ") .. oid:sub(1, 7) .. "  "
    local name = text(list(commit.author).name, "Unknown author"):gsub("%c", " ")
    local row = add({
      span(label, "accent"), span(truncate(name, math.max(1, cells - width(label))), "muted"),
    }, nil, nil, "commit:" .. oid)
    row.commit = oid
    for _, line in ipairs(wrap(commit.messageHeadline, math.max(1, cells - 2))) do
      add("  " .. line).commit = oid
    end
    if open then
      local patch = pr.patches[oid]
      if not patch.files then add(patch.error or "Loading diff…", "muted")
      elseif #patch.files == 0 then add("No changed files", "muted")
      else
        for _, file in ipairs(patch.files) do
          add(aligned(cells, { span(truncate(file.filename, cells), "info", true) }, stats(file)))
          if type(file.patch) == "string" then
            buffer:append(ui.diff(file.patch, cells, { path = file.filename }))
          else add("Patch unavailable on GitHub", "muted") end
        end
      end
    end
  end
end

return function(pr, columns)
  local data = pr.data
  local cells = math.max(1, columns - 4)
  local buffer = ui.buffer {
    expanded = pr.expanded,
    default_open = function(key) return diff.default_open(pr, key) end,
  }
  local function add(line, style, fold, id)
    if type(line) == "string" then line = { span(line:gsub("%c", " "), style) } end
    return buffer:line(line, { id = id, fold = fold })
  end
  if not data then
    add(pr.error and "Could not load pull request" or "Loading pull request…", "muted")
    if pr.error then buffer:append(ui.markdown(pr.error, cells)) end
  elseif pr.tab == "Commits" then
    commits(pr, add, cells, buffer)
  elseif pr.tab == "Diff" then
    local open = buffer:open("Changes")
    buffer:fold("Changes", aligned(cells, {
      span(open and "▾ " or "▸ ", "muted"), span("Files", "info", true),
      span(" (" .. data.changedFiles .. ")", "muted"),
    }, stats(data)), function() files(pr, add, cells, buffer) end)
  elseif pr.tab == "Comments" then
    comments(pr, add, cells, buffer)
  elseif pr.tab == "Checks" then
    add(aligned(cells, { span("  CI results", "info", true) }, { pr.checks.summary }), nil, nil, "Checks")
    checks.render(pr.checks, buffer, cells)
  else
    for index, line in ipairs(ui.markdown(data.title, cells, { bold = true })) do
      add(line, nil, nil, index == 1 and "Overview" or nil)
    end
    add("")
    byline(data, add, cells)
    add(aligned(cells, {
      span(data.headRefName, "special"),
      span(" → ", "muted"), span(data.baseRefName, "info"),
    }, { span(data.headRefOid:sub(1, 7), "muted") }))
    local changes = stats(data)
    table.insert(changes, 1, span(data.changedFiles .. (data.changedFiles == 1 and " file  " or " files  "), "muted"))
    add(aligned(cells, changes, { review_status(pr) }))
    local merge = merge_status(data)
    if merge then add({ merge }) end
    if pr.branch_action then
      local label = pr.branch_action == "fix" and "f  Resolve with agent…" or "u  Update branch…"
      add(label, "info", nil, "branch").action = pr.branch_action
    end
    stack(pr, add, cells)
    if pr.errors and pr.errors.stack then add(pr.errors.stack, "warning") end
    add("")
    local lines = body_rows(data, cells)
    if #lines == 0 then add("No description.", "muted") end
    buffer:append(lines)
  end
  local illustrated = false
  for _, item in ipairs(buffer) do
    if item.line.images then illustrated = true end
    table.insert(item.line, 1, span(" "))
  end
  if illustrated and pr.gallery then pr.gallery.insert(buffer, cells) end
  return buffer
end
