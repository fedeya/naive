local M = {}

---@param text string
---@return {text: string, start: integer, stop: integer}[]
local function tokenize(text)
  local texts, starts, stops = {}, {}, {}
  local pos, len, n = 1, #text, 0
  while pos <= len do
    local s, e = text:find("^[%w_]+", pos)
    if not s then
      s, e = text:find("^%s+", pos)
    end
    if not s then
      local byte = text:byte(pos)
      local size = 1
      if byte >= 0xF0 then
        size = 4
      elseif byte >= 0xE0 then
        size = 3
      elseif byte >= 0xC0 then
        size = 2
      end
      s, e = pos, math.min(len, pos + size - 1)
    end
    n = n + 1
    texts[n], starts[n], stops[n] = text:sub(s, e), s, e
    pos = e + 1
  end
  return texts, starts, stops, n
end

---@param ranges {start: integer, stop: integer}[]
---@return {start: integer, stop: integer}[]
local function merge_ranges(ranges)
  if #ranges <= 1 then
    return ranges
  end
  local merged = { { start = ranges[1].start, stop = ranges[1].stop } }
  for i = 2, #ranges do
    local prev = merged[#merged]
    local curr = ranges[i]
    if curr.start <= prev.stop + 1 then
      prev.stop = math.max(prev.stop, curr.stop)
    else
      merged[#merged + 1] = { start = curr.start, stop = curr.stop }
    end
  end
  return merged
end

---Compute changed byte ranges for a paired deletion/addition line.
---@param old_text string
---@param new_text string
---@return {start: integer, stop: integer}[]? old_ranges
---@return {start: integer, stop: integer}[]? new_ranges
function M.diff_lines(old_text, new_text)
  if old_text == new_text or old_text == "" or new_text == "" or #old_text > 512 or #new_text > 512 then
    return nil, nil
  end
  local a_text, a_start, a_stop, na = tokenize(old_text)
  local b_text, b_start, b_stop, nb = tokenize(new_text)

  local prefix = 0
  while prefix < na and prefix < nb and a_text[prefix + 1] == b_text[prefix + 1] do
    prefix = prefix + 1
  end

  local suffix = 0
  while suffix < (na - prefix) and suffix < (nb - prefix) and a_text[na - suffix] == b_text[nb - suffix] do
    suffix = suffix + 1
  end

  local a_mid = na - prefix - suffix
  local b_mid = nb - prefix - suffix
  if a_mid == 0 and b_mid == 0 then
    return nil, nil
  end

  local kept_a, kept_b = {}, {}
  local function is_word(tok)
    return tok:find("%S") ~= nil
  end
  local matched_words = 0
  for idx = 1, prefix do
    if is_word(a_text[idx]) then
      matched_words = matched_words + 1
    end
  end
  for idx = 0, suffix - 1 do
    if is_word(a_text[na - idx]) then
      matched_words = matched_words + 1
    end
  end

  if a_mid > 0 and b_mid > 0 and a_mid <= 64 and b_mid <= 64 then
    local stride = b_mid + 1
    local dp = {}
    for k = 0, (a_mid + 1) * stride - 1 do
      dp[k] = 0
    end
    for i = 1, a_mid do
      local tok_a = a_text[prefix + i]
      local row_off = i * stride
      local prev_off = (i - 1) * stride
      for j = 1, b_mid do
        if tok_a == b_text[prefix + j] then
          dp[row_off + j] = dp[prev_off + j - 1] + 1
        else
          local up, left = dp[prev_off + j], dp[row_off + j - 1]
          dp[row_off + j] = up >= left and up or left
        end
      end
    end
    local i, j = a_mid, b_mid
    while i > 0 and j > 0 do
      if a_text[prefix + i] == b_text[prefix + j] then
        kept_a[prefix + i] = true
        kept_b[prefix + j] = true
        if is_word(a_text[prefix + i]) then
          matched_words = matched_words + 1
        end
        i = i - 1
        j = j - 1
      elseif dp[(i - 1) * stride + j] >= dp[i * stride + j - 1] then
        i = i - 1
      else
        j = j - 1
      end
    end
  end

  local words_a, words_b = 0, 0
  for idx = 1, na do
    if is_word(a_text[idx]) then
      words_a = words_a + 1
    end
  end
  for idx = 1, nb do
    if is_word(b_text[idx]) then
      words_b = words_b + 1
    end
  end
  local total = math.min(words_a, words_b)
  if total == 0 or (matched_words / total) < 0.25 then
    return nil, nil
  end

  local old_ranges, new_ranges = {}, {}
  for idx = prefix + 1, na - suffix do
    if not kept_a[idx] then
      old_ranges[#old_ranges + 1] = { start = a_start[idx], stop = a_stop[idx] }
    end
  end
  for idx = prefix + 1, nb - suffix do
    if not kept_b[idx] then
      new_ranges[#new_ranges + 1] = { start = b_start[idx], stop = b_stop[idx] }
    end
  end

  return merge_ranges(old_ranges), merge_ranges(new_ranges)
end

---Pair contiguous deleted and added lines inside a hunk and return word-diff ranges by line index.
---@param lines Naive.DiffLine[]
---@return table<integer, {start: integer, stop: integer}[]>
function M.hunk_ranges(lines)
  local by_line = {}
  local i, n = 1, #lines
  while i <= n do
    if lines[i].kind == "removed" then
      local rem_start = i
      while i <= n and lines[i].kind == "removed" do
        i = i + 1
      end
      local add_start = i
      while i <= n and lines[i].kind == "added" do
        i = i + 1
      end
      local rem_count = add_start - rem_start
      local add_count = i - add_start
      local pairs = math.min(rem_count, add_count)
      for k = 0, pairs - 1 do
        local old_idx = rem_start + k
        local new_idx = add_start + k
        local old_body = (lines[old_idx].text or ""):sub(2)
        local new_body = (lines[new_idx].text or ""):sub(2)
        local old_r, new_r = M.diff_lines(old_body, new_body)
        if old_r and #old_r > 0 then
          by_line[old_idx] = old_r
        end
        if new_r and #new_r > 0 then
          by_line[new_idx] = new_r
        end
      end
    else
      i = i + 1
    end
  end
  return by_line
end

---Overlay word-diff byte ranges onto syntax-highlighted spans.
---@param spans Naive.Span[]
---@param ranges? {start: integer, stop: integer}[]
---@param highlight_bg string
---@return Naive.Span[]
function M.apply(spans, ranges, highlight_bg)
  if not ranges or #ranges == 0 then
    return spans
  end
  local out = {}
  local offset = 1
  local r_idx = 1
  local r_count = #ranges

  for _, part in ipairs(spans) do
    local text = part.text or ""
    local len = #text
    local part_start = offset
    local part_end = offset + len - 1
    offset = offset + len

    if len == 0 then
      out[#out + 1] = part
    else
      while r_idx <= r_count and ranges[r_idx].stop < part_start do
        r_idx = r_idx + 1
      end
      local cursor = part_start
      local k = r_idx
      while k <= r_count and ranges[k].start <= part_end do
        local range = ranges[k]
        if range.start > cursor then
          local seg = text:sub(cursor - part_start + 1, range.start - part_start)
          out[#out + 1] = {
            text = seg,
            style = part.style,
            background = part.background,
            bold = part.bold,
            italic = part.italic,
          }
        end
        local hi_start = math.max(cursor, range.start)
        local hi_end = math.min(part_end, range.stop)
        if hi_end >= hi_start then
          local seg = text:sub(hi_start - part_start + 1, hi_end - part_start + 1)
          out[#out + 1] = {
            text = seg,
            style = part.style,
            background = highlight_bg,
            bold = part.bold,
            italic = part.italic,
          }
          cursor = hi_end + 1
        end
        if range.stop <= part_end then
          k = k + 1
        else
          break
        end
      end
      if cursor <= part_end then
        local seg = text:sub(cursor - part_start + 1)
        out[#out + 1] = {
          text = seg,
          style = part.style,
          background = part.background,
          bold = part.bold,
          italic = part.italic,
        }
      end
    end
  end

  return out
end

return M
