-- Byte offsets count bytes before the cursor, so an empty draft starts at 0.
---@class Naive.CompletionRange
---@field start integer
---@field finish integer

---@class Naive.Suggestion
---@field label string
---@field detail? string
---@field insert string
---@field source? string

---@class Naive.CompletionResult
---@field items Naive.Suggestion[]
---@field range Naive.CompletionRange
---@field pending boolean
---@field hint? string

---@class Naive.CompletionContext
---@field text string
---@field cursor? integer
---@field session? Naive.Session
---@field sessions? Naive.Session[]
---@field cwd? string

---@class Naive.CompletionQuery: Naive.CompletionContext
---@field query string
---@field trigger string

---@class Naive.CompletionSource
---@field name string
---@field trigger string
---@field scope? "word"|"start" Match the current word or the entire prefix.
---@field enabled? fun(ctx: Naive.CompletionContext): boolean
---@field complete fun(ctx: Naive.CompletionQuery, refresh?: fun()): Naive.Suggestion[], string?, boolean?

local M = {}
local Engine = {}
Engine.__index = Engine

---@param opts {sources: Naive.CompletionSource[]}
function M.new(opts)
  return setmetatable({ sources = opts.sources }, Engine)
end

local function boundary(text, offset)
  assert(math.type(offset) == "integer" and offset >= 0 and offset <= #text
    and utf8.offset(text, 0, offset + 1) == offset + 1, "Expected a UTF-8 byte boundary")
end

---@param text string
---@param range Naive.CompletionRange
---@param item Naive.Suggestion
---@return string text, integer cursor
function M.apply(text, range, item)
  boundary(text, range.start)
  boundary(text, range.finish)
  assert(range.start <= range.finish, "Reversed completion range")
  return text:sub(1, range.start) .. item.insert .. text:sub(range.finish + 1), range.start + #item.insert
end

-- Pick the nearest trigger first, then the longest literal at that position.
-- Only sources sharing the winning range and trigger run.
local function match(sources, ctx, before)
  local word = (before:match("^.*%s()") or 1) - 1
  local start, length, matches = -1, 0, {}
  for _, source in ipairs(sources) do
    local at = source.scope == "start" and 0 or word
    local n = #source.trigger
    if at >= start and (at > start or n >= length)
      and before:sub(at + 1, at + n) == source.trigger
      and (not source.enabled or source.enabled(ctx)) then
      if at > start or n > length then start, length, matches = at, n, {} end
      matches[#matches + 1] = source
    end
  end
  return matches, start, length
end

---@param ctx Naive.CompletionContext
---@param on_update? fun(result: Naive.CompletionResult)
---@return Naive.CompletionResult
function Engine:complete(ctx, on_update)
  local cursor = ctx.cursor or #ctx.text
  boundary(ctx.text, cursor)
  local before = ctx.text:sub(1, cursor)
  local matches, start, length = match(self.sources, ctx, before)
  local result = { items = {}, pending = false, range = { start = cursor, finish = cursor } }
  -- A newer query supersedes a pending callback on this engine.
  self.refresh = nil
  if #matches == 0 then return result end
  result.range.start = start
  local query = setmetatable({
    cursor = cursor, trigger = matches[1].trigger, query = before:sub(start + length + 1),
  }, { __index = ctx })
  local function refresh()
    if self.refresh == refresh then on_update(self:complete(ctx, on_update)) end
  end
  for _, source in ipairs(matches) do
    local items, hint, pending = source.complete(query, on_update and refresh)
    result.hint = result.hint or hint
    result.pending = result.pending or pending == true
    for _, item in ipairs(items) do
      result.items[#result.items + 1] = {
        source = source.name, label = item.label, detail = item.detail, insert = item.insert,
      }
    end
  end
  if on_update and result.pending then self.refresh = refresh end
  return result
end

---Adapt range edits to the whole-draft replacements used by ui.input.
---@param context? {session?: Naive.Session, sessions?: Naive.Session[], cwd?: string}
function Engine:provider(context)
  return function(text)
    local result = self:complete(setmetatable({ text = text }, { __index = context }))
    local choices = {}
    for i, item in ipairs(result.items) do
      choices[i] = { text = M.apply(text, result.range, item), label = item.label, detail = item.detail }
    end
    return choices, result.hint
  end
end

return M
