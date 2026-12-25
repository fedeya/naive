-- File and hunk folds inherit the detail level until explicitly toggled.
local order = require("naive.review.order")
local M = {}

function M.index(files)
  for i, file in ipairs(files) do
    file.key = "file:" .. file.filename
    file.hunks = {}
    if type(file.patch) == "string" then
      local hunk
      for _, line in ipairs(naive.diff.parse(file.patch)) do
        if not hunk or line.kind == "hunk" then
          local key = "hunk:" .. (#file.hunks + 1) .. ":" .. file.filename
          hunk = { key = key, file = file.key, lines = {}, position = i }
          file.hunks[#file.hunks + 1] = hunk
        end
        hunk.lines[#hunk.lines + 1] = line
      end
    end
  end
end

function M.default_open(pr, key)
  if key:match("^thread:") or key:match("^step:") then return true end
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

local function reveal_file(pr, key, position)
  local step = order.step(pr, position)
  if step then pr.expanded[order.key(step)] = true end
  pr.expanded.Changes, pr.expanded[key], pr.rows = true, true, nil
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
