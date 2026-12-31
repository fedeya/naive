local diff = require("naive.review.diff")
local order = require("naive.review.order")
local ui = require("naive.ui")
local checks = require("naive.review.checks")
local markdown = require("naive.markdown")
local timestamp = require("naive.timestamp")
local compact = require("naive.review.bots")
local render = require("naive.diff.render")
local span = ui.span

local function text(value, fallback)
  if type(value) == "string" and value ~= "" then
    return value
  end
  return fallback or ""
end

local function list(value)
  return type(value) == "table" and value or {}
end

local function author(user)
  return "@" .. (list(user).login or "ghost")
end

local function join(left, right)
  if #right > 0 then
    left[#left + 1] = span("  ")
    for _, part in ipairs(right) do
      left[#left + 1] = part
    end
  end
  return left
end

local function stats(file)
  return { span("+" .. file.additions, "success"), span("  −" .. file.deletions, "removed") }
end

local function decorate(lines)
  for _, line in ipairs(lines) do
    if line.background == "code" then
      line.background = "review.code"
    elseif line.heading and line.heading < 3 then
      line.background = "review.heading"
    end
  end
  return lines
end

local function body_rows(item)
  local html = text(item.bodyHTML)
  if html:find("%S") then
    return decorate(ui.html(html, nil, { logical = true }))
  end
  local body = text(item.body)
  if not body:gsub("<!%-%-.-%-%->", ""):find("%S") then
    return {}
  end
  return decorate(ui.markdown(body, nil, { logical = true }))
end

local function posted(item)
  return timestamp(item.createdAt) or timestamp(item.submittedAt)
end

local function ago(at)
  if not at then
    return ""
  end
  local seconds = math.floor(os.time() - at)
  if seconds < 60 then
    return "just now"
  end
  if seconds < 3600 then
    return seconds // 60 .. "m ago"
  end
  if seconds < 86400 then
    return seconds // 3600 .. "h ago"
  end
  if seconds < 604800 then
    return seconds // 86400 .. "d ago"
  end
  if seconds < 2592000 then
    return seconds // 604800 .. "w ago"
  end
  if seconds < 31536000 then
    return seconds // 2592000 .. "mo ago"
  end
  return seconds // 31536000 .. "y ago"
end

local function byline(data, add)
  local created = timestamp(data.createdAt)
  local opened = created and " opened " .. ago(created) or ""
  local line = { span(author(data.author), "special", true), span(opened, "muted") }
  local label, at = "Updated", timestamp(data.updatedAt)
  if data.state == "MERGED" then
    label, at = "Merged", timestamp(data.mergedAt)
  elseif data.state == "CLOSED" then
    label, at = "Closed", timestamp(data.closedAt)
  elseif at == created then
    at = nil
  end
  if at then
    line[#line + 1] = span("  " .. label .. " " .. ago(at), "muted")
  end
  add(line, nil, nil, "byline")
end

local function body(lines, prefix, emit, gallery)
  local blocks = markdown.blocks
  local function emit_line(line, suffix, fold, parent)
    if prefix then
      line.indent = prefix
      table.insert(line, 1, span(prefix, "muted"))
    end
    local row = emit(line, suffix, fold)
    if parent then
      row.parent = parent
    end
    return row
  end
  local i = 1
  while i <= #lines do
    local block = lines[i].code_block
    if block and blocks and blocks[block.language] then
      local j = i
      while j < #lines and lines[j + 1].code_block == block do
        j = j + 1
      end
      local rendered = markdown.lookup(block.language, block.text)
      if rendered and (rendered.lines or (rendered.image and gallery)) then
        if rendered.image then
          local row = emit({ indent = prefix }, "diagram:" .. i)
          row.code_block = block
          row.rendered_image = { image = rendered.image, alt = rendered.alt or block.language }
        else
          for n, rline in ipairs(rendered.lines) do
            local copy = { background = rline.background }
            for k, part in ipairs(rline) do
              copy[k] = part
            end
            local row = emit_line(copy, "fence:" .. i .. ":" .. n)
            if n == 1 then
              row.code_block = block
            end
          end
        end
        local toggle = emit_line({ span("▾ " .. block.language, "muted") }, "fence:" .. i, true)
        for k = i, j do
          emit_line(lines[k], k, nil, toggle.fold)
        end
      else
        for k = i, j do
          local row = emit_line(lines[k], k)
          if k == i then
            row.code_block = block
          end
        end
      end
      i = j + 1
    else
      emit_line(lines[i], i)
      i = i + 1
    end
  end
end

local function comment(item, key, at, add, gallery)
  local preview, links = compact(list(item.author).login or "", text(item.body))
  local lines = body_rows(item)
  local empty = #lines == 0 and not preview
  local header = { span(empty and "   " or " ▾ ", "muted"), span(author(item.author), "special", true) }
  if item.state == "APPROVED" then
    header[#header + 1] = span("  ✓ Approved", "success")
  elseif item.state == "CHANGES_REQUESTED" then
    header[#header + 1] = span("  Changes requested", "removed")
  elseif item.state and item.state ~= "COMMENTED" then
    header[#header + 1] = span("  " .. item.state:lower():gsub("_", " "), "muted")
  end
  if at then
    header[#header + 1] = span("  " .. ago(at), "muted")
  end
  add(header, nil, not empty and key or nil, key).gap = 1
  local prefix = "   "
  local function child(line, suffix, full, fold)
    local id = fold and ("fence:" .. key .. ":" .. suffix) or (key .. ":" .. suffix)
    local row = add(line, nil, fold and id or nil, id)
    row.parent, row.url, row.full = key, line.url, full
    if full ~= nil then
      row.report_owner = key
    end
    return row
  end
  if preview then
    body(ui.markdown(preview, nil, { logical = true }), prefix, function(line, i, fold)
      return child(line, "summary:" .. i, false, fold)
    end, gallery)
    child({ span(prefix, "muted"), span("Show full comment", "info", true) }, "expand", false).report = true
    child({ span(prefix, "muted"), span("Show summary", "info", true) }, "collapse", true).report = true
    if links and text(item.bodyHTML):find("%S") then
      for _, link in ipairs(links) do
        lines[#lines + 1] = { span(link.label .. "  ", "muted", true), span(link.url, "info"), url = link.url }
      end
    end
  end
  body(lines, prefix, function(line, i, fold)
    return child(line, i, preview and true, fold)
  end, gallery)
end

local function location(thread)
  local path = thread.path:gsub("%c", " ")
  local last = tonumber(thread.line) or tonumber(thread.originalLine)
  if not last then
    return path
  end
  local first = tonumber(thread.startLine)
  local range = first and first ~= last and (first .. "–") or ""
  return path .. ":" .. range .. last
end

local function thread_header(thread, count, at)
  local path = location(thread)
  local file = path:match("[^/]+$") or path
  local directory = path:sub(1, #path - #file)
  local inactive = thread.isOutdated or thread.isResolved
  local header = { span(" ▾ ", "muted"), span(directory, "muted"), span(file, inactive and "muted" or "text", true) }
  header.wrap_words = true
  local state = thread.isOutdated and "Outdated" or thread.isResolved and "✓ Resolved" or "Open"
  header[#header + 1] = span("  " .. state, inactive and "muted" or "accent")
  if count > 1 or (count == 1 and not at) then
    header[#header + 1] = span("  " .. count .. (count == 1 and " reply" or " replies"), "muted")
  end
  if at and (count > 0 or inactive) then
    header.activity = (count > 0 and "Last reply " or "") .. ago(at)
  end
  return header
end

local function inline_header(thread, comments, count, at)
  local inactive = thread.isResolved or thread.isOutdated
  local right = {}
  if count > 0 then
    right[1] = span(count .. (count == 1 and " reply  " or " replies  "), "muted")
  end
  if thread.isOutdated then
    right[#right + 1] = span("Outdated", "muted")
  elseif thread.isResolved then
    right[#right + 1] = span("✓ Resolved", "accent")
  else
    right[#right + 1] = span("● Open", "warning")
  end
  local title = author(list(comments[1]).author)
  if at then
    right[#right + 1] = span("  " .. (count > 0 and "Last reply " or "") .. ago(at), "muted")
  end
  return join({ span("   ▾ ", "muted"), span(title, inactive and "muted" or "info", true) }, right)
end

local function thread_context(thread, hunks)
  local side = thread.diffSide == "LEFT" and "old_line" or "new_line"
  local function find(hunk, target)
    for i, line in ipairs(hunk.lines) do
      if line[side] == target then
        return i
      end
    end
  end
  if not thread.isOutdated and type(thread.line) == "number" then
    for _, hunk in ipairs(hunks or {}) do
      local index = find(hunk, thread.line)
      if index then
        return hunk, index, true
      end
    end
  end
  local original = list(list(thread.context).nodes)[1]
  local patch = text(list(original).diffHunk)
  if patch ~= "" and type(thread.originalLine) == "number" then
    local hunk = { lines = diff.parse(patch) }
    return hunk, find(hunk, thread.originalLine), false
  end
end

local function excerpt(thread, hunks, emit)
  local hunk, index, current = thread_context(thread, hunks)
  if not index then
    return
  end
  local lines, ranges = render.highlight(thread.path, hunk)
  local first = current and tonumber(thread.startLine)
  local before = first and math.min(5, math.max(2, thread.line - first)) or 2
  local start, last = math.max(1, index - before), math.min(#lines, index + 1)
  local function number(line)
    return (thread.diffSide == "LEFT" and line.old_line) or line.new_line or line.old_line
  end
  local digits = 2
  for i = start, last do
    digits = math.max(digits, #tostring(number(lines[i]) or 0))
  end
  for i = start, last do
    local line = lines[i]
    local n = number(line)
    if n then
      local code = render.styled_code_spans(line, ranges[line.source], line.kind)
      code.background = line.background or "code"
      local sign, color = " ", "border"
      if line.kind == "added" then
        sign, color = "+", "success"
      elseif line.kind == "removed" then
        sign, color = "−", "removed"
      end
      local label = string.format("  %" .. digits .. "d ", n)
      code.prefix_spans =
        { span(label, i == index and "accent" or "muted", i == index), span("│ " .. sign .. " ", color) }
      code.continuation_span = { span(string.rep(" ", #label)), span("│   ", color) }
      emit(code, "code:" .. i).jump = current
    end
  end
  return true
end

local function discussion(thread, add, hunk, gallery, hunks)
  local comments = thread.comments.nodes
  local key = diff.thread_key(thread, hunk)
  local count = #comments - 1
  local function emit(line, suffix, fold)
    local id = fold and ("fence:" .. key .. ":" .. suffix) or (suffix and key .. ":" .. suffix or key)
    local item = add(line, nil, (id == key or fold) and id or nil, id)
    item.thread = thread
    if suffix then
      item.parent = key
    elseif hunk then
      item.parent = hunk.key
    end
    if hunk then
      item.file, item.hunk = hunk.position, hunk.key
    end
    return item
  end
  local at = posted(comments[#comments] or {})
  local header = hunk and inline_header(thread, comments, count, at) or thread_header(thread, count, at)
  header.background = (hunk or thread.isOutdated or thread.isResolved) and "surface" or "review.heading"
  emit(header).gap = not hunk and 1 or nil
  local has_code = not hunk and excerpt(thread, hunks, emit)
  for i, item in ipairs(comments) do
    local prefix, marker = "   ", " ● "
    if hunk then
      prefix, marker = " │  ", i == 1 and " ╭─ " or " ├─ "
    elseif i > 1 then
      prefix, marker = "      ", "   ↳  "
    end
    local by =
      { span(marker, not hunk and i == 1 and "special" or "muted"), span(author(item.author), "special", true) }
    local row = emit(join(by, { span(ago(posted(item)), "muted") }), item.id .. ":author")
    if not hunk and (has_code or i > 1) then
      row.padding_top = 1
    end
    body(body_rows(item), prefix, function(line, part, fold)
      return emit(line, item.id .. ":" .. part, fold)
    end, gallery)
  end
  if hunk or thread.viewerCanReply then
    local last = { span(hunk and " ╰─" or "  ╰─", hunk and "muted" or "border") }
    if thread.viewerCanReply then
      last[2], last[3] = span(" r ", "accent", true), span(hunk and "reply" or "Reply", "muted")
    end
    emit(last, "end").reply = thread.viewerCanReply
  end
end

local function review_status(pr)
  local decision = text(pr.data.reviewDecision):lower():gsub("_", " ")
  local summary = span(decision, "warning")
  if decision == "approved" then
    summary = span("✓ Approved", "accent")
  elseif decision == "changes requested" then
    summary = span("Changes requested", "removed")
  elseif decision == "review required" then
    summary = span("Review required", "warning")
  end
  return summary
end

local function merge_status(data)
  if data.state ~= "OPEN" then
    return
  end
  local base = text(data.baseRefName, "the base")
  if data.mergeable == "CONFLICTING" then
    return span("✗ Conflicts with " .. base, "removed")
  end
  if data.mergeable == "MERGEABLE" then
    return span("✓ No conflicts with " .. base, "accent")
  end
  if data.mergeable == "UNKNOWN" then
    return span("◷ Checking conflicts with " .. base, "muted")
  end
end

local function stack(pr, add)
  local entries = pr.stack and pr.stack.entries or {}
  if #entries < 2 and not (pr.stack and pr.stack.number) then
    return
  end
  local position = 0
  for index, entry in ipairs(entries) do
    if entry.current then
      position = index
    end
  end
  add("")
  add(
    join({
      span(pr.stack.number and "GitHub stack #" .. pr.stack.number or "PR chain", "info", true),
      span(" on " .. text(pr.stack.base, "the base"), "muted"),
    }, { span(position .. " of " .. #entries .. (pr.stack.more and "+" or ""), "muted") }),
    nil,
    nil,
    "Stack"
  )
  for _, entry in ipairs(entries) do
    local right = {}
    if entry.mergeable == "CONFLICTING" then
      right[1] = span("  ✗ Conflicts", "removed")
    elseif entry.isDraft then
      right[1] = span("  Draft", "muted")
    end
    local label = "#" .. entry.number .. " "
    local title = text(entry.title):gsub("%c", " ")
    local row = add(
      join({
        span(entry.current and "● " or "  ", "accent"),
        span(label, entry.current and "accent" or "special", entry.current),
        span(title, entry.current and "text" or "muted"),
      }, right),
      nil,
      nil,
      "stack:" .. entry.number
    )
    if not entry.current then
      row.url = "https://github.com/" .. pr.repo .. "/pull/" .. entry.number
    end
  end
  if pr.stack.more then
    add("  More on GitHub", "warning")
  end
end

local function comments(pr, add)
  local entries, pending = {}, 0
  local function push(item, at, thread)
    entries[#entries + 1] = { item = item, at = at, thread = thread, index = #entries + 1 }
  end
  for _, thread in ipairs(pr.threads or {}) do
    if not thread.isResolved and not thread.isOutdated then
      pending = pending + 1
    end
    local nodes = thread.comments.nodes
    push(thread, posted(nodes[#nodes] or {}), true)
  end
  for _, item in ipairs(list(pr.data.comments)) do
    push(item, posted(item))
  end
  for _, item in ipairs(list(pr.data.reviews)) do
    if text(item.body) ~= "" or item.state ~= "COMMENTED" then
      push(item, posted(item))
    end
  end
  table.sort(entries, function(a, b)
    if a.at == b.at then
      return a.index < b.index
    end
    return (a.at or -math.huge) > (b.at or -math.huge)
  end)
  local label = pending .. (pending == 1 and " open thread" or " open threads")
  local summary = { span(" ", "muted"), indent = " " }
  local decision = review_status(pr)
  if pr.threads then
    summary[#summary + 1] = span(label, "text", true)
    summary.activity = "Newest first"
  else
    summary[#summary + 1] = span("Newest first", "muted")
  end
  if decision.text ~= "" then
    summary[#summary + 1] = span("  ·  ", "muted")
    summary[#summary + 1] = decision
  end
  add(summary, nil, nil, "Comments")
  if not pr.threads then
    add("    " .. (pr.errors.threads or "Loading threads…"), "muted")
  elseif #entries == 0 then
    add("    No comments", "muted")
  end
  local by_path = {}
  for _, file in ipairs(pr.files or {}) do
    by_path[file.filename] = file.hunks
  end
  local function card(line, style, fold, id)
    if not line.background then
      line.background, line.wrap_words = "panel", true
    end
    return add(line, style, fold, id)
  end
  for _, entry in ipairs(entries) do
    if entry.thread then
      discussion(entry.item, card, nil, pr.gallery, by_path[entry.item.path])
    else
      comment(entry.item, "comment:" .. (entry.item.id or entry.index), entry.at, card, pr.gallery)
    end
  end
end

local function attach(buffer, row, threads)
  row.discussions = threads
  for _, thread in ipairs(threads or {}) do
    buffer:mark(thread.id, row)
  end
end

local function attach_discussions(buffer, row, anchors, old_line, new_line, add, hunk, gallery)
  if not anchors then
    return
  end
  local left = old_line and anchors["LEFT" .. old_line]
  local right = new_line and anchors["RIGHT" .. new_line]
  local discussions = left or right
  if left and right then
    discussions = { table.unpack(left) }
    for _, thread in ipairs(right) do
      discussions[#discussions + 1] = thread
    end
  end
  attach(buffer, row, discussions)
  for _, thread in ipairs(discussions or {}) do
    discussion(thread, add, hunk, gallery)
  end
end

local function patch_rows(file, hunk, add, anchors, buffer, pr)
  local split = pr and pr.effective_layout == "split" and pr.doc_width and pr.doc_width >= 88
  render.emit_hunk(file.filename, hunk, function(line, fold, id)
    return add(line, nil, fold, id)
  end, {
    layout = pr and pr.effective_layout,
    width = pr and pr.doc_width,
    header_width = split and pr.doc_width or nil,
    fallback_raw = true,
    lead = "  ",
    on_header = function(hrow)
      hrow.file = hunk.position
    end,
    on_row = function(row)
      row.file = hunk.position
      attach_discussions(buffer, row, anchors, row.old_line, row.new_line, add, hunk, pr and pr.gallery)
    end,
  })
end

local function files(pr, add, buffer)
  if not pr.files then
    return add("    " .. (pr.errors.files or "Loading files…"), "muted")
  end
  if order.shown(pr) and pr.guide.partial then
    add("   The agent saw only part of this diff", "muted", nil, "order")
  end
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
    local generated = render.is_generated(path)
    local changes = stats(file)
    if generated then
      table.insert(changes, 1, span("generated  ", "muted"))
    end
    local label = path:gsub("%c", " ")
    local dir, name = label:match("^(.-)([^/]+)$")
    local file_header = join({
      span("   ▾  ", "accent"),
      span(dir or "", "muted"),
      span(name or label, "text", true),
    }, changes)
    file_header.background = "diff.file"
    local header = buffer:fold(file.key, file_header, function()
      if #file.hunks == 0 then
        add("    No patch available · open on GitHub", "muted")
      end
      for _, hunk in ipairs(file.hunks) do
        patch_rows(file, hunk, add, anchors[path], buffer, pr)
      end
    end)
    header.file, header.generated = position, generated
    attach(buffer, header, anchors[path] and anchors[path].file)
  end
  local steps = order.shown(pr)
  for index, step in ipairs(steps or {}) do
    local key = order.key(index)
    local prefix = " ▾ " .. index .. "  "
    local row = buffer:fold(key, { span(prefix, "accent"), span(step.title:gsub("%c", " "), "info", true) }, function()
      for _, position in ipairs(step.files) do
        file_rows(position)
      end
    end)
    row.step, row.file = index, step.files[1]
  end
  if not steps then
    for position in ipairs(pr.files) do
      file_rows(position)
    end
  end
  if #pr.files < pr.data.changedFiles then
    add("    More files on GitHub", "warning")
  end
end

local function commits(pr, add, buffer)
  add({ span("Commits", "info", true), span("   Enter toggles diff", "muted") }, nil, nil, "Commits")
  if not pr.commits then
    return add(pr.errors.commits or "Loading commits…", "muted")
  end
  if #pr.commits == 0 then
    return add("No commits", "muted")
  end
  for _, commit in ipairs(pr.commits) do
    local oid = commit.oid
    local open = pr.patches and pr.patches[oid]
    local label = "▾ " .. oid:sub(1, 7) .. "  "
    local name = text(list(commit.author).name, "Unknown author"):gsub("%c", " ")
    local row = add({
      span(label, "accent"),
      span(name, "muted"),
    }, nil, nil, "commit:" .. oid)
    row.commit = oid
    row.fold = row.id
    add("  " .. commit.messageHeadline, nil, nil, row.id .. ":title").commit = oid
    local previous = buffer.parent
    buffer.parent = row.id
    if open then
      local patch = pr.patches[oid]
      if not patch.files then
        add(patch.error or "Loading diff…", "muted")
      elseif #patch.files == 0 then
        add("No changed files", "muted")
      else
        for _, file in ipairs(patch.files) do
          local key = row.id .. ":file:" .. file.filename
          local fhead = join({ span(file.filename, "text", true) }, stats(file))
          fhead.background = "diff.file"
          add(fhead, nil, nil, key)
          if type(file.patch) == "string" then
            file.lines = file.lines or diff.parse(file.patch)
            local lines, ranges = render.highlight(file.filename, file)
            local digits = render.max_digits { file }
            local hunk
            for index, line in ipairs(lines) do
              local styled = line.kind == "hunk"
                  and render.hunk_header({ lines = { file.lines[line.source] } }, { fallback_raw = true })
                or render.unified_line(line, ranges, { digits = digits, lead = "  " })
              local patch_row = add(styled, nil, nil, "commit-patch:" .. index .. ":" .. key)
              if index == 1 or line.kind == "hunk" then
                hunk = patch_row.id
              end
              patch_row.source, patch_row.hunk = file.lines[line.source], hunk
            end
          else
            add("Patch unavailable on GitHub", "muted")
          end
        end
      end
    end
    buffer.parent = previous
  end
end

return function(pr)
  local data = pr.data
  local buffer = { marks = {}, ids = {} }
  function buffer:mark(key, row)
    self.marks[key] = row.id
  end
  function buffer:resolve(key)
    return self.marks[key]
  end
  function buffer:line(line, item)
    item = item or {}
    item.parent, item.line = self.parent, line
    local key = item.id or item.fold
    if not key then
      local parts = {}
      for i, part in ipairs(line) do
        parts[i] = part.text
      end
      local label = (self.parent or pr.tab) .. ":" .. table.concat(parts)
      self.ids[label] = (self.ids[label] or 0) + 1
      key = "label:" .. self.ids[label] .. ":" .. label
    end
    item.id, self[#self + 1] = key, item
    return item
  end
  function buffer:append(lines)
    for _, line in ipairs(lines) do
      self:line(line)
    end
  end
  function buffer:fold(key, line, children)
    local row = self:line(line, { fold = key })
    local parent = self.parent
    self.parent = key
    children()
    self.parent = parent
    return row
  end
  local function add(line, style, fold, id)
    if type(line) == "string" then
      line = { span(line:gsub("%c", " "), style) }
    end
    return buffer:line(line, { id = id, fold = fold })
  end
  if not data then
    add(pr.error and "Could not load pull request" or "Loading pull request…", "muted")
    if pr.error then
      buffer:append(ui.markdown(pr.error, nil, { logical = true }))
    end
  elseif pr.tab == "Commits" then
    commits(pr, add, buffer)
  elseif pr.tab == "Diff" then
    buffer:fold(
      "Changes",
      join({
        span("▾ ", "muted"),
        span("Files", "info", true),
        span(" (" .. data.changedFiles .. ")", "muted"),
      }, stats(data)),
      function()
        files(pr, add, buffer)
      end
    )
  elseif pr.tab == "Comments" then
    comments(pr, add)
  elseif pr.tab == "Checks" then
    add(join({ span("  CI results", "info", true) }, { pr.checks.summary }), nil, nil, "Checks")
    checks.render(pr.checks, buffer)
  else
    for index, line in ipairs(ui.markdown(data.title, nil, { bold = true, logical = true })) do
      add(line, nil, nil, index == 1 and "Overview" or nil)
    end
    add("")
    byline(data, add)
    add(join({
      span(data.headRefName, "special"),
      span(" → ", "muted"),
      span(data.baseRefName, "info"),
    }, { span(data.headRefOid:sub(1, 7), "muted") }))
    local changes = stats(data)
    table.insert(changes, 1, span(data.changedFiles .. (data.changedFiles == 1 and " file  " or " files  "), "muted"))
    add(join(changes, { review_status(pr) }))
    local merge = merge_status(data)
    if merge then
      add { merge }
    end
    if pr.branch_action then
      local label = pr.branch_action == "fix" and "gf  Resolve with agent…" or "u  Update branch…"
      add(label, "info", nil, "branch").action = pr.branch_action
    end
    stack(pr, add)
    if pr.errors and pr.errors.stack then
      add(pr.errors.stack, "warning")
    end
    add("")
    local lines = body_rows(data)
    if #lines == 0 then
      add("No description.", "muted")
    else
      body(lines, nil, function(line, suffix, fold)
        local id = fold and ("fence:overview:" .. suffix) or nil
        return buffer:line(line, { id = id, fold = id })
      end, pr.gallery)
    end
  end
  local illustrated = false
  for _, item in ipairs(buffer) do
    if item.line.images or item.rendered_image then
      illustrated = true
    end
    if not item.source and not item.split_row and not item.rendered_image then
      table.insert(item.line, 1, span(" "))
    end
  end
  if illustrated and pr.gallery then
    pr.gallery.insert(buffer)
  end
  return buffer
end
