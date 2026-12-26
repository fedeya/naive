-- Ordered character matching, ranked by word starts and unbroken runs.
local M = {}

---@class Naive.FuzzyText
---@field chars string[] Lowercase characters.
---@field starts boolean[] Whether each one begins a word.

local function is_ascii(text)
  return not text:find("[\128-\255]")
end

local function is_ascii_sep(b)
  return b <= 47 or (b >= 58 and b <= 64) or (b >= 91 and b <= 96) or (b >= 123 and b <= 126)
end

---@param text string
---@return string[]
function M.chars(text)
  local chars = {}
  if is_ascii(text) then
    for i = 1, #text do chars[i] = text:sub(i, i) end
  elseif utf8.len(text) then
    for _, code in utf8.codes(text) do chars[#chars + 1] = utf8.char(code) end
  else
    for i = 1, #text do chars[i] = text:sub(i, i) end
  end
  return chars
end

---@param text string
---@return Naive.FuzzyText
function M.prepare(text)
  local chars, starts = {}, {}
  if is_ascii(text) then
    local prev = 32 -- space
    for i = 1, #text do
      local b = text:byte(i)
      starts[i] = is_ascii_sep(prev) or (prev >= 97 and prev <= 122 and b >= 65 and b <= 90)
      prev = b
      chars[i] = (b >= 65 and b <= 90) and string.char(b + 32) or text:sub(i, i)
    end
    return { chars = chars, starts = starts }
  end
  chars = M.chars(text)
  local previous = " "
  for i, char in ipairs(chars) do
    starts[i] = previous:match("^[%s%p]$") ~= nil
      or (previous:match("^%l$") and char:match("^%u$")) ~= nil
    previous = char
    chars[i] = #char == 1 and char:lower() or naive.str.lower(char)
  end
  return { chars = chars, starts = starts }
end

---@param query string
---@return string[][]
function M.compile(query)
  local terms = {}
  local lowered = is_ascii(query) and query:lower() or naive.str.lower(query)
  for word in lowered:gmatch("%S+") do
    terms[#terms + 1] = M.chars(word)
  end
  return terms
end

---@param text Naive.FuzzyText
---@param term string[]
---@return number? score, integer[]? positions
local function match_term(text, term)
  local chars, starts = text.chars, text.starts
  local n, m = #chars, #term
  local first_char = term[1]
  local best, best_positions
  for first = 1, n - m + 1 do
    if chars[first] == first_char then
      local positions, score = { first }, starts[first] and 24 or 8
      local at = first
      for i = 2, m do
        local from = at + 1
        local want = term[i]
        at = from
        while at <= n and chars[at] ~= want do at = at + 1 end
        -- Later starts have less text left, so none of them can match either.
        if at > n then return best, best_positions end
        positions[i] = at
        score = score + 8 + (at == from and 12 or starts[at] and 8 or 0) - math.min(at - from, 6)
      end
      score = score - math.min(first - 1, 6)
      if not best or score > best then best, best_positions = score, positions end
    end
  end
  return best, best_positions
end

---Every space-separated term must match. An empty query matches everything.
---@param text Naive.FuzzyText
---@param query string|string[][]
---@return number? score, table<integer, true> positions Character indexes.
function M.match(text, query)
  local terms = type(query) == "table" and query or M.compile(query)
  if #terms == 0 then return 0, {} end
  local score, positions = 0, {}
  for _, term in ipairs(terms) do
    local points, found = match_term(text, term)
    if not points or not found then return nil, {} end
    score = score + points
    for _, at in ipairs(found) do positions[at] = true end
  end
  return score, positions
end

return M
