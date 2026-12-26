local diff = require("naive.review.diff")
local order = require("naive.review.order")
local ui = require("naive.ui")
local checks = require("naive.review.checks")
local compact = require("naive.review.bots")
local span = ui.span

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

-- Source is independent of the window. Let the reader wrap long labels.
local function join(left, right)
  if #right > 0 then
    left[#left + 1] = span("  ")
    for _, part in ipairs(right) do left[#left + 1] = part end
  end
  return left
end

local function stats(file)
  return { span("+" .. file.additions, "accent"), span("  −" .. file.deletions, "removed") }
end

-- Mark the sections of a long description with a band across the panel, and
-- give code a background that stands out from it.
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
  if not body:gsub("<!%-%-.-%-%->", ""):find("%S") then return {} end
  return decorate(ui.markdown(body, nil, { logical = true }))
end

local function message(item, emit, guide, label, report)
  local date = text(item.createdAt, text(item.submittedAt)):sub(1, 10)
  local marker = report and "  ▾ "
  local left = { span(guide or marker or "    ", "muted"), span(author(item.author), "special", true) }
  if label then left[#left + 1] = span("  " .. label, label == "approved" and "accent" or "muted") end
  emit(join(left, { span(date, "muted") }), "author")
  local prefix = guide and "    │  " or "    "
  local function emit_lines(lines, summary)
    for i, line in ipairs(lines) do
      line.indent = prefix
      table.insert(line, 1, span(prefix, "muted"))
      emit(line, summary and "summary:" .. i or i)
    end
  end
  if report then
    emit_lines(ui.markdown(report.preview, nil, { logical = true }), true)
    emit({}, "body")
  end
  local lines = body_rows(item)
  if report and report.links and text(item.bodyHTML):find("%S") then
    for _, link in ipairs(report.links) do
      lines[#lines + 1] = { span(link.label .. "  ", "muted", true), span(link.url, "info"), url = link.url }
    end
  end
  emit_lines(lines)
end

local function location(thread)
  local path = thread.path:gsub("%c", " ")
  local last = tonumber(thread.line) or tonumber(thread.originalLine)
  if not last then return path end
  local first = tonumber(thread.startLine)
  local range = first and first ~= last and (first .. "–") or ""
  return path .. ":" .. range .. last
end

local function discussion(thread, add, hunk)
  local comments = thread.comments.nodes
  local inactive = thread.isResolved or thread.isOutdated
  local key = diff.thread_key(thread, hunk)
  local count = #comments - 1
  local right = {}
  if count > 0 then right[1] = span(count .. (count == 1 and " reply  " or " replies  "), "muted") end
  if thread.isOutdated then right[#right + 1] = span("Outdated", "muted")
  elseif thread.isResolved then right[#right + 1] = span("✓ Resolved", "accent")
  else right[#right + 1] = span("● Open", "warning") end
  local title = hunk and author(list(comments[1]).author) or location(thread)
  local function emit(line, suffix)
    local id = suffix and key .. ":" .. suffix or key
    local item = add(line, nil, id == key and key or nil, id)
    item.thread = thread
    if suffix then item.parent = key elseif hunk then item.parent = hunk.key end
    if hunk then item.file, item.hunk = hunk.position, hunk.key end
    return item
  end
  emit(join({
    span("   ▾ ", "muted"),
    span(title, inactive and "muted" or "info", true),
  }, right))
  for i, comment in ipairs(comments) do
    message(comment, function(line, part) emit(line, comment.id .. ":" .. part) end,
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

local function merge_status(data)
  if data.state ~= "OPEN" then return end
  local base = text(data.baseRefName, "the base")
  if data.mergeable == "CONFLICTING" then return span("✗ Conflicts with " .. base, "removed") end
  if data.mergeable == "MERGEABLE" then return span("✓ No conflicts with " .. base, "accent") end
  -- GitHub works this out in the background after each push.
  if data.mergeable == "UNKNOWN" then return span("◷ Checking conflicts with " .. base, "muted") end
end

-- List the stack in the order it can merge. Enter on a row opens that pull request.
local function stack(pr, add)
  local entries = pr.stack and pr.stack.entries or {}
  if #entries < 2 and not (pr.stack and pr.stack.number) then return end
  local position = 0
  for index, entry in ipairs(entries) do
    if entry.current then position = index end
  end
  add("")
  add(join({
    span(pr.stack.number and "GitHub stack #" .. pr.stack.number or "PR chain", "info", true), span(" on " .. text(pr.stack.base, "the base"), "muted"),
  }, { span(position .. " of " .. #entries .. (pr.stack.more and "+" or ""), "muted") }), nil, nil, "Stack")
  for _, entry in ipairs(entries) do
    local right = {}
    if entry.mergeable == "CONFLICTING" then right[1] = span("  ✗ Conflicts", "removed")
    elseif entry.isDraft then right[1] = span("  Draft", "muted") end
    local label = "#" .. entry.number .. " "
    local title = text(entry.title):gsub("%c", " ")
    local row = add(join({
      span(entry.current and "● " or "  ", "accent"),
      span(label, entry.current and "accent" or "special", entry.current),
      span(title, entry.current and "text" or "muted"),
    }, right), nil, nil, "stack:" .. entry.number)
    if not entry.current then row.url = "https://github.com/" .. pr.repo .. "/pull/" .. entry.number end
  end
  if pr.stack.more then add("  More on GitHub", "warning") end
end

local function comments(pr, add)
  local pending, closed = {}, {}
  for _, thread in ipairs(pr.threads or {}) do
    table.insert((thread.isResolved or thread.isOutdated) and closed or pending, thread)
  end
  local label = pr.threads and (#pending .. (#pending == 1 and " open thread" or " open threads")) or "Threads"
  add(join({ span("  " .. label, "info", true) }, { review_status(pr) }), nil, nil, "Comments")
  for _, group in ipairs({ pending, closed }) do
    for _, thread in ipairs(group) do discussion(thread, add) end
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
      local preview, links = compact(list(item.author).login or "", text(item.body))
      local key = preview and "report:" .. (item.id or item.url or index)
      local report = key and { preview = preview, links = links }
      message(item, function(line, part)
        if not key then add(line, nil, nil, "message:" .. (item.id or item.url or index) .. ":" .. part) return end
        -- Two sibling folds share one toggle. The author owns the summary
        -- and the separator below it owns the full comment.
        local id = part == "author" and key or key .. ":" .. part
        local row = add(line, nil, part == "author" and key or nil, id)
        row.report, row.url = key, line.url
        if part == "body" then row.details = true
        elseif part ~= "author" then row.parent = type(part) == "number" and key .. ":body" or key end
      end, nil, label, report)
    end
  elseif pr.threads and #pr.threads == 0 then add("    No comments", "muted") end
end

local function attach(buffer, row, threads)
  row.discussions = threads
  for _, thread in ipairs(threads or {}) do buffer:mark(thread.id, row) end
end

-- The indexed patch belongs to one revision. Both orders and thread
-- updates can reuse its immutable syntax spans.
local function highlighted(file, part)
  if not part.highlighted or part.renderer ~= ui.diff then
    part.highlighted = ui.diff(part.lines, nil, { path = file.filename, logical = true })
    part.renderer = ui.diff
  end
  return part.highlighted
end

local function patch_rows(file, hunk, add, anchors, buffer)
  local lines = highlighted(file, hunk)
  for index, line in ipairs(lines) do
    local first = index == 1
    local side = line.new_line and "R" .. line.new_line or line.old_line and "L" .. line.old_line
    local id = first and hunk.key or "patch:" .. (side or "note" .. index) .. ":" .. hunk.key
    local row = add(line, nil, first and hunk.key or nil, id)
    if not first then row.parent = hunk.key end
    row.file, row.hunk = hunk.position, hunk.key
    row.source = hunk.lines[line.source]
    if anchors then
      local left = line.old_line and anchors["LEFT" .. line.old_line]
      local right = line.new_line and anchors["RIGHT" .. line.new_line]
      local discussions = left or right
      if left and right then
        discussions = { table.unpack(left) }
        for _, thread in ipairs(right) do discussions[#discussions + 1] = thread end
      end
      attach(buffer, row, discussions)
      for _, thread in ipairs(discussions or {}) do discussion(thread, add, hunk) end
    end
  end
end

local function files(pr, add, buffer)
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
    local changes = stats(file)
    local label = path:gsub("%c", " ")
    local dir, name = label:match("^(.-)([^/]+)$")
    local header = buffer:fold(file.key, join({
      span("   ▾  ", "accent"),
      span(dir or "", "muted"), span(name or label, "accent", true),
    }, changes), function()
      if #file.hunks == 0 then add("    No patch available · open on GitHub", "muted") end
      for _, hunk in ipairs(file.hunks) do
        patch_rows(file, hunk, add, anchors[path], buffer)
      end
    end)
    header.file = position
    attach(buffer, header, anchors[path] and anchors[path].file)
  end
  local steps = order.shown(pr)
  for index, step in ipairs(steps or {}) do
    local key = order.key(index)
    local prefix = " ▾ " .. index .. "  "
    local row = buffer:fold(key, { span(prefix, "accent"), span(step.title:gsub("%c", " "), "info", true) }, function()
      for _, position in ipairs(step.files) do file_rows(position) end
    end)
    row.step, row.file = index, step.files[1]
  end
  if not steps then
    for position in ipairs(pr.files) do file_rows(position) end
  end
  if #pr.files < pr.data.changedFiles then add("    More files on GitHub", "warning") end
end

local function commits(pr, add, buffer)
  add({ span("Commits", "info", true), span("   Enter toggles diff", "muted") }, nil, nil, "Commits")
  if not pr.commits then return add(pr.errors.commits or "Loading commits…", "muted") end
  if #pr.commits == 0 then return add("No commits", "muted") end
  for _, commit in ipairs(pr.commits) do
    local oid = commit.oid
    local open = pr.patches and pr.patches[oid]
    local label = "▾ " .. oid:sub(1, 7) .. "  "
    local name = text(list(commit.author).name, "Unknown author"):gsub("%c", " ")
    local row = add({
      span(label, "accent"), span(name, "muted"),
    }, nil, nil, "commit:" .. oid)
    row.commit = oid
    row.fold = row.id
    add("  " .. commit.messageHeadline, nil, nil, row.id .. ":title").commit = oid
    local previous = buffer.parent
    buffer.parent = row.id
    if open then
      local patch = pr.patches[oid]
      if not patch.files then add(patch.error or "Loading diff…", "muted")
      elseif #patch.files == 0 then add("No changed files", "muted")
      else
        for _, file in ipairs(patch.files) do
          local key = row.id .. ":" .. file.filename
          add(join({ span(file.filename, "info", true) }, stats(file)), nil, nil, key)
          if type(file.patch) == "string" then
            file.lines = file.lines or diff.parse(file.patch)
            local hunk
            for index, line in ipairs(highlighted(file, file)) do
              local patch = add(line, nil, nil, "commit-patch:" .. index .. ":" .. key)
              if index == 1 or line.kind == "hunk" then hunk = patch.id end
              patch.source, patch.hunk = file.lines[line.source], hunk
            end
          else add("Patch unavailable on GitHub", "muted") end
        end
      end
    end
    buffer.parent = previous
  end
end

-- Build every child once, including folded ones. The document reader owns
-- visibility. Marks connect GitHub discussions to their original patch lines.
return function(pr)
  local data = pr.data
  local buffer = { marks = {}, ids = {} }
  function buffer:mark(key, row) self.marks[key] = row.id end
  function buffer:resolve(key) return self.marks[key] end
  function buffer:line(line, item)
    item = item or {}
    item.parent, item.line = self.parent, line
    local key = item.id or item.fold
    if not key then
      local parts = {}
      for i, part in ipairs(line) do parts[i] = part.text end
      local label = (self.parent or pr.tab) .. ":" .. table.concat(parts)
      self.ids[label] = (self.ids[label] or 0) + 1
      key = "label:" .. self.ids[label] .. ":" .. label
    end
    item.id, self[#self + 1] = key, item
    return item
  end
  function buffer:append(lines)
    for _, line in ipairs(lines) do self:line(line) end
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
    if type(line) == "string" then line = { span(line:gsub("%c", " "), style) } end
    return buffer:line(line, { id = id, fold = fold })
  end
  if not data then
    add(pr.error and "Could not load pull request" or "Loading pull request…", "muted")
    if pr.error then buffer:append(ui.markdown(pr.error, nil, { logical = true })) end
  elseif pr.tab == "Commits" then
    commits(pr, add, buffer)
  elseif pr.tab == "Diff" then
    buffer:fold("Changes", join({
      span("▾ ", "muted"), span("Files", "info", true),
      span(" (" .. data.changedFiles .. ")", "muted"),
    }, stats(data)), function() files(pr, add, buffer) end)
  elseif pr.tab == "Comments" then
    comments(pr, add)
  elseif pr.tab == "Checks" then
    add(join({ span("  CI results", "info", true) }, { pr.checks.summary }), nil, nil, "Checks")
    checks.render(pr.checks, buffer)
  else
    for index, line in ipairs(ui.markdown(data.title, nil, { bold = true, logical = true })) do
      add(line, nil, nil, index == 1 and "Overview" or nil)
    end
    -- Set the title apart from the facts about the pull request.
    add("")
    add(join({
      span(author(data.author) .. "  ", "muted"), span(data.headRefName, "special"),
      span(" → ", "muted"), span(data.baseRefName, "info"),
    }, { span(data.headRefOid:sub(1, 7), "muted") }))
    local changes = stats(data)
    table.insert(changes, 1, span(data.changedFiles .. (data.changedFiles == 1 and " file  " or " files  "), "muted"))
    add(join(changes, { review_status(pr) }))
    local merge = merge_status(data)
    if merge then add({ merge }) end
    if pr.branch_action then
      local label = pr.branch_action == "fix" and "gf  Resolve with agent…" or "u  Update branch…"
      add(label, "info", nil, "branch").action = pr.branch_action
    end
    stack(pr, add)
    if pr.errors and pr.errors.stack then add(pr.errors.stack, "warning") end
    add("")
    local lines = body_rows(data)
    if #lines == 0 then add("No description.", "muted") end
    buffer:append(lines)
  end
  local illustrated = false
  for _, item in ipairs(buffer) do
    if item.line.images then illustrated = true end
    if not item.source then table.insert(item.line, 1, span(" ")) end
  end
  if illustrated and pr.gallery then pr.gallery.insert(buffer) end
  return buffer
end
