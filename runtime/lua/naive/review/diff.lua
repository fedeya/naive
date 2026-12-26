-- File and hunk folds inherit the detail level until explicitly toggled.
local order = require("naive.review.order")
local M = {}

-- The parser normalizes CRLF for display. Line exports also need the
-- original bytes between LF separators, including trailing CRs.
function M.parse(patch)
  local lines = naive.diff.parse(patch)
  if patch:find("\r", 1, true) then
    local start = 1
    for _, line in ipairs(lines) do
      local stop = patch:find("\n", start, true) or #patch + 1
      line.raw = patch:sub(start, stop - 1)
      start = stop + 1
    end
  end
  return lines
end

-- A new revision must get fresh source records and thread targets. Only
-- the presentation of byte-identical hunks can cross that boundary.
local function reusable(hunk, old)
  if not old or not old.highlighted or #old.lines ~= #hunk.lines then return false end
  for i, line in ipairs(hunk.lines) do
    local cached = old.lines[i]
    if cached.text ~= line.text or cached.kind ~= line.kind or cached.new_line ~= line.new_line
      or cached.old_line ~= line.old_line then return false end
  end
  return true
end

function M.index(files, previous)
  local prior = {}
  for _, file in ipairs(previous or {}) do
    for _, hunk in ipairs(file.hunks) do prior[hunk.key] = hunk end
  end
  for i, file in ipairs(files) do
    file.key = "file:" .. file.filename
    file.hunks = {}
    if type(file.patch) == "string" then
      local hunk
      for _, line in ipairs(M.parse(file.patch)) do
        if not hunk or line.kind == "hunk" then
          local old, new = line.text:match("^@@ %-(%d+)[^ ]* %+(%d+)")
          local location = old and old .. "," .. new or "part" .. (#file.hunks + 1)
          local key = "hunk:" .. location .. ":" .. file.filename
          hunk = { key = key, file = file.key, lines = {}, position = i }
          file.hunks[#file.hunks + 1] = hunk
        end
        hunk.lines[#hunk.lines + 1] = line
      end
      for _, part in ipairs(file.hunks) do
        local old = prior[part.key]
        if reusable(part, old) then part.highlighted, part.renderer = old.highlighted, old.renderer end
      end
    end
  end
end

function M.level(pr, level)
  pr.expanded.Changes = level > 1
  for _, file in ipairs(pr.files or {}) do
    pr.expanded[file.key] = level >= 3
    for _, hunk in ipairs(file.hunks) do pr.expanded[hunk.key] = level ~= 3 end
  end
  for _, thread in ipairs(pr.threads or {}) do pr.expanded[M.thread_key(thread, true)] = false end
  return "Changes"
end

function M.thread_key(thread, inline)
  if inline then return "inline:" .. thread.id end
  return "thread:" .. thread.id
end

local function reveal_file(pr, key, position)
  local step = order.step(pr, position)
  if step then pr.expanded[order.key(step)] = true end
  pr.expanded.Changes, pr.expanded[key] = true, true
  return key
end

local function reveal(pr, target)
  reveal_file(pr, target.file, target.position)
  pr.expanded[target.key] = true
  return target.key
end

-- Use the range on GitHub's side of the patch. A deletion and its replacement
-- can have the same line number but refer to different rows.
function M.reveal_thread(pr, thread)
  if thread.isOutdated then return nil, "Outdated thread · no current line" end
  for position, file in ipairs(pr.files or {}) do
    if file.filename == thread.path then
      if type(thread.line) ~= "number" then return reveal_file(pr, file.key, position) end
      local side = thread.diffSide == "LEFT" and "old_line" or "new_line"
      for _, hunk in ipairs(file.hunks) do
        for _, line in ipairs(hunk.lines) do
          if line[side] == thread.line then return reveal(pr, hunk) end
        end
      end
    end
  end
  return nil, "Line unavailable in this patch · open on GitHub"
end

-- Jump in the order on screen even when the destination file is folded.
function M.jump(pr, item, step)
  local changes, rank = {}, {}
  for index, position in ipairs(order.positions(pr)) do
    rank[position] = index
    for _, hunk in ipairs(pr.files[position].hunks) do changes[#changes + 1] = hunk end
  end
  if #changes == 0 then return end
  local target
  local current = item and item.file and rank[item.file] or 0
  local in_hunk = item and item.hunk
  for index, hunk in ipairs(changes) do
    if in_hunk == hunk.key then
      target = changes[index + step]
      break
    end
    if not in_hunk then
      if step > 0 and rank[hunk.position] >= current then target = hunk break end
      if step < 0 and rank[hunk.position] < current then target = hunk end
    end
  end
  if not target then target = step > 0 and changes[1] or changes[#changes] end
  return reveal(pr, target)
end

return M
