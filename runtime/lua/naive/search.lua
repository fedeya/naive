local ui = require("naive.ui")
local jumplist = require("naive.jumplist")
local locations = require("naive.locations")
local M = {}
local searches = setmetatable({}, { __mode = "k" })

local function reader(ctx)
  return ctx and ctx.document and ctx.cursor and ctx or nil
end

---@param ctx Naive.DocumentAction
local function last(ctx)
  return (searches[ctx.buffer] or {})[ctx.key]
end

---@param ctx Naive.DocumentAction
---@param match Naive.DocumentMatch
---@param extend boolean Keep the selection that the reader has or restores.
local function land(ctx, query, match, extend)
  ctx.reader:move(match, { extend = extend, center = true })
  ctx.reader:highlight(query)
end

local function report(query, match, backward)
  if not match then
    naive.notify("No matches for " .. query)
  elseif match.wrapped then
    naive.notify(backward and "Search continued from the end" or "Search continued from the start")
  end
end

---One row above the statusline, as wide as the reader. It moves up a row when
---it would cover the match.
local function bar(id, backward, state)
  local place = { x = 0 }
  local prefix = ui.text({ { ui.span(backward and " ? " or " / ", "accent", true) } }, { width = 3 })
  local missing = ui.text({ { ui.span(" No matches ", "warning") } }, { width = 12 })
  return function(ctx, field)
    local row = ui.document_row(id, state.match or state.top)
    if row then
      place = row
    end
    local columns = math.min(ctx.width, math.max(30, place.width or ctx.width))
    local y = math.max(0, ctx.height - 2)
    if state.match and row and row.y == y then
      y = math.max(0, y - 1)
    end
    return {
      x = math.max(0, math.min(place.x, ctx.width - columns)),
      y = y,
      width = columns,
      height = 1,
      dim = false,
      background = "search.bar",
      view = ui.row { prefix, field, state.missing and missing or nil },
    }
  end
end

---Act on the reader of a prompt. If its document just changed, wait for the
---next frame unless a later action replaces this one.
local function act(id, state, run)
  local turn, tries = (state.turn or 0) + 1, 0
  state.turn = turn
  local function try()
    if state.turn ~= turn then
      return
    end
    local _, stale = ui.document_action(id, run)
    if stale and tries < 60 then
      tries = tries + 1
      naive.defer(16, try)
    end
  end
  try()
end

---@param ctx Naive.DocumentAction
---@param backward boolean
local function open(ctx, backward)
  local id, count, extend = ctx.reader.id, ctx.count, ctx.mode == "x"
  local origin = ctx.reader:save()
  local jump_origin = ctx.mode == "n" and locations.current({ ctx = ctx }) or nil
  local previous = last(ctx)
  local state = { top = ctx.top }

  local function preview(query)
    state.match, state.missing = nil, false
    act(id, state, function(now)
      local from = now.reader:restore(origin)
      if query == "" then
        return
      end
      state.match = now.document:find(query, { from = from, backward = backward, count = count })
      state.missing = not state.match
      if state.match then
        land(now, query, state.match, extend)
      end
    end)
  end

  local operator = ctx.mode == "o"
  local query =
    ui.input("Search", nil, { on_change = not operator and preview or nil, view = bar(id, backward, state) })
  if query == "" then
    query = previous and previous.query
    if not query then
      naive.notify("No previous search")
    end
  end
  if operator then
    local motion
    if query then
      ui.document_action(id, function(now)
        if now.revision ~= ctx.revision then
          return
        end
        now.mode = "o"
        local match = now.document:find(query, { backward = backward, count = count })
        if match and not match.open then
          searches[now.buffer] = searches[now.buffer] or {}
          searches[now.buffer][now.key] = { query = query, backward = backward }
          ctx.revision = now.buffer.revision
          local line = now.cursor.byte == 0 and match.byte == 0
          motion = now:motion(match, line and "line" or "character", "exclusive")
        end
        report(query, match, backward)
      end)
    end
    return motion or ctx:no_target()
  end
  act(id, state, function(now)
    local from = now.reader:restore(origin)
    if not query then
      return
    end
    searches[now.buffer] = searches[now.buffer] or {}
    searches[now.buffer][now.key] = { query = query, backward = backward }
    local match = now.document:find(query, { from = from, backward = backward, count = count })
    if match then
      if jump_origin and (not from or match.item ~= from.item or match.line ~= from.line) then
        jumplist.push(jump_origin)
      end
      land(now, query, match, extend)
    end
    report(query, match, backward)
  end)
end

local function again(ctx, reverse)
  ctx = reader(ctx)
  if not ctx then
    return
  end
  local previous = last(ctx)
  if not previous then
    if ctx.mode ~= "o" then
      naive.notify("No previous search")
    end
    return ctx:no_target()
  end
  local backward = previous.backward ~= reverse
  local match = ctx.document:find(previous.query, { backward = backward, count = ctx.count })
  if ctx.mode == "o" then
    return match and not match.open and ctx:motion(match, "character", "exclusive") or ctx:no_target()
  end
  if match then
    if ctx.mode == "n" and (not ctx.cursor or match.item ~= ctx.cursor.item or match.line ~= ctx.cursor.line) then
      jumplist.push(locations.current({ ctx = ctx }))
    end
    land(ctx, previous.query, match, ctx.mode == "x")
  end
  report(previous.query, match, backward)
end

---Ask for text and move to its next match in the document.
function M.forward(ctx)
  if reader(ctx) then
    return open(ctx, false)
  end
end

---Ask for text and move to its previous match in the document.
function M.backward(ctx)
  if reader(ctx) then
    return open(ctx, true)
  end
end

---Repeat the last search of this reader in its direction.
function M.next(ctx)
  return again(ctx, false)
end

---Repeat the last search of this reader against its direction.
function M.previous(ctx)
  return again(ctx, true)
end

return M
