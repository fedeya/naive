-- Ordered character matching, ranked by word starts and unbroken runs.
local M = {}

---@class Naive.FuzzyText
---@field chars string[] Lowercase characters.
---@field starts boolean[] Whether each one begins a word.

---@param text string
---@return string[]
function M.chars(text)
  local chars = {}
  if utf8.len(text) then
    for _, code in utf8.codes(text) do chars[#chars + 1] = utf8.char(code) end
  else
    for i = 1, #text do chars[i] = text:sub(i, i) end
  end
  return chars
end

---@param text string
---@return Naive.FuzzyText
function M.prepare(text)
  local chars, starts = M.chars(text), {}
  local previous = " "
  for i, char in ipairs(chars) do
    starts[i] = previous:match("^[%s%p]$") ~= nil
      or (previous:match("^%l$") and char:match("^%u$")) ~= nil
    previous = char
    chars[i] = #char == 1 and char:lower() or naive.str.lower(char)
  end
  return { chars = chars, starts = starts }
end

---@param text Naive.FuzzyText
---@param term string[]
---@return number? score, integer[]? positions
local function match_term(text, term)
  local chars, starts = text.chars, text.starts
  local best, best_positions
  for first = 1, #chars - #term + 1 do
    if chars[first] == term[1] then
      local positions, score = { first }, starts[first] and 24 or 8
      local at = first
      for i = 2, #term do
        local from = at + 1
        at = from
        while at <= #chars and chars[at] ~= term[i] do at = at + 1 end
        -- Later starts have less text left, so none of them can match either.
        if at > #chars then return best, best_positions end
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
---@param query string
---@return number? score, table<integer, true> positions Character indexes.
function M.match(text, query)
  local score, positions = 0, {}
  for word in naive.str.lower(query):gmatch("%S+") do
    local points, found = match_term(text, M.chars(word))
    if not points or not found then return nil, {} end
    score = score + points
    for _, at in ipairs(found) do positions[at] = true end
  end
  return score, positions
end

return M
