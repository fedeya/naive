local render = require("naive.diff.render")
local M = {}

function M.previous(files)
  local prior = {}
  for _, file in ipairs(files or {}) do
    for _, hunk in ipairs(file.hunks or {}) do
      prior[hunk.key] = hunk
    end
  end
  return prior
end

function M.index(file, path, position, prior, key_suffix)
  file.key = "file:" .. path
  for index, hunk in ipairs(file.hunks) do
    local header = hunk.lines[1].text
    local old, new = header:match("^@@ %-(%d+)[^ ]* %+(%d+)")
    local location = old and old .. "," .. new or "part" .. index
    hunk.header, hunk.old_start, hunk.new_start = header, tonumber(old), tonumber(new)
    hunk.file, hunk.file_index, hunk.hunk_index = file.key, position, index
    hunk.key = "hunk:" .. location .. ":" .. key_suffix(path, index)
    local cached = prior[hunk.key]
    if render.reusable(hunk, cached) then
      hunk.highlighted, hunk.word_ranges, hunk.renderer = cached.highlighted, cached.word_ranges, cached.renderer
    end
  end
end

return M
