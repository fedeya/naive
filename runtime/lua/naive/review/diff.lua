-- File and hunk folds inherit the detail level until explicitly toggled.
local M = {}

function M.index(files)
  local changes = {}
  for i, file in ipairs(files) do
    file.key = "file:" .. file.filename
    file.hunks = {}
    local patch = file.patch
    if type(patch) == "string" and patch ~= "" then
      local first = 1
      repeat
        local last = patch:find("\n@@ ", first, true) or #patch + 1
        local key = "hunk:" .. (#file.hunks + 1) .. ":" .. file.filename
        local hunk = { key = key, file = file.key, patch = patch:sub(first, last - 1), position = i }
        file.hunks[#file.hunks + 1] = hunk
        changes[#changes + 1] = hunk
        first = last + 1
      until first > #patch
    end
  end
  return changes
end

-- GitHub supplies bare hunks. Give the native diff renderer a single-row
-- file header for language detection, then omit it from the patch display.
function M.lines(path, patch, width)
  local ext = path:match("%.([%w_+-]+)$")
  if not ext or #ext + 2 > width then return naive.ui.diff(patch, width) end
  local lines = naive.ui.diff("x." .. ext .. "\n" .. patch, width)
  table.remove(lines, 1)
  return lines
end

function M.open(pr, key)
  if pr.expanded[key] ~= nil then return pr.expanded[key] end
  if key:match("^thread:") then return true end
  if key:match("^file:") then return pr.level >= 3 end
  if key:match("^hunk:") then return pr.level ~= 3 end
  return false
end

function M.level(pr, level)
  pr.level, pr.rows = level, nil
  for key in pairs(pr.expanded) do
    if key:match("^file:") or key:match("^hunk:") or key:match("^inline:") then pr.expanded[key] = nil end
  end
  pr.expanded.Changes = level > 1
  return "Changes"
end

function M.thread_key(thread, inline)
  if inline then return "inline:" .. thread.id end
  return ((thread.isResolved or thread.isOutdated) and "closed:" or "thread:") .. thread.id
end

local function reveal(pr, target)
  pr.expanded.Changes, pr.expanded[target.file], pr.expanded[target.key] = true, true, true
  pr.rows = nil
  return target.key
end

-- Use the range on GitHub's side of the patch. A deletion and its replacement
-- can have the same line number but refer to different rows.
function M.reveal_thread(pr, thread)
  if thread.isOutdated then return nil, "Outdated thread · no current line" end
  for _, file in ipairs(pr.files or {}) do
    if file.filename == thread.path then
      if type(thread.line) ~= "number" then
        pr.expanded.Changes, pr.expanded[file.key], pr.rows = true, true, nil
        return file.key
      end
      for _, hunk in ipairs(file.hunks) do
        local old, removed, new, added = hunk.patch:match("^@@ %-(%d+),?(%d*) %+(%d+),?(%d*) @@")
        local start, count = new, added
        if thread.diffSide == "LEFT" then start, count = old, removed end
        start, count = tonumber(start), tonumber(count) or 1
        if start and thread.line >= start and thread.line < start + count then
          return reveal(pr, hunk)
        end
      end
    end
  end
  return nil, "Line unavailable in this patch · open on GitHub"
end

-- Jump in patch order even when the destination file is folded.
function M.jump(pr, item, step)
  local changes = pr.changes
  if not changes or #changes == 0 then return end
  local target
  local position = item and item.file or 0
  local in_hunk = item and item.hunk
  for index, hunk in ipairs(changes) do
    if in_hunk == hunk.key then
      target = changes[index + step]
      break
    end
    if not in_hunk then
      if step > 0 and hunk.position >= position then target = hunk break end
      if step < 0 and hunk.position < position then target = hunk end
    end
  end
  if not target then target = step > 0 and changes[1] or changes[#changes] end
  return reveal(pr, target)
end

return M
