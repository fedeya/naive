local ui = require("naive.ui")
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
local function land(ctx, query, match)
  ctx.reader:move(match, { extend = ctx.mode == "x", center = true })
  ctx.reader:highlight(query)
end

local function report(query, match, backward)
  if not match then
    naive.notify("No matches for " .. query)
  elseif match.wrapped then
    naive.notify(backward and "Search continued from the end" or "Search continued from the start")
  end
end

---A bar at the bottom of the screen, as wide as the reader. It moves above a
---match that it would cover.
local function bar(key, backward, state)
  local place = { x = 0 }
  return function(ctx, field)
    local row = ui.document_row(key, state.match or state.top)
    if row then
      place = row
    end
    local columns = math.min(ctx.width, math.max(30, place.width or ctx.width))
    local y = math.max(0, ctx.height - 3)
    if state.match and row and row.y >= y then
      y = math.max(0, row.y - 4)
    end
    return {
      x = math.max(0, math.min(place.x, ctx.width - columns)),
      y = y,
      width = columns,
      height = 3,
      view = ui.frame {
        ui.row {
          ui.text({ { ui.span(backward and " ?" or " /", "accent", true) } }, { width = 2 }),
          field,
        },
        title = { ui.span(backward and " Search backward " or " Search ", "info", true) },
        status = state.missing and { ui.span(" No matches ", "warning") } or nil,
        footer = {
          ui.span(" Enter ", "text"),
          ui.span("jump  ", "muted"),
          ui.span("Esc ", "text"),
          ui.span("cancel ", "muted"),
        },
        style = "accent",
      },
    }
  end
end

---@param ctx Naive.DocumentAction
---@param backward boolean
local function open(ctx, backward)
  local key, buffer, count = ctx.key, ctx.buffer, ctx.count
  local origin = ctx.reader:save()
  local previous = last(ctx)
  local state = { top = ctx.top }

  local function preview(query)
    state.match, state.missing = nil, false
    ui.document_action(key, function(now)
      if now.buffer ~= buffer then
        return
      end
      local from = now.reader:restore(origin)
      if query == "" then
        return
      end
      state.match = now.document:find(query, { from = from, backward = backward, count = count })
      state.missing = not state.match
      if state.match then
        land(now, query, state.match)
      end
    end)
  end

  local query = ui.input("Search", nil, { on_change = preview, view = bar(key, backward, state) })
  if query == "" then
    query = previous and previous.query
    if not query then
      naive.notify("No previous search")
    end
  end
  ui.document_action(key, function(now)
    if now.buffer ~= buffer then
      return
    end
    local from = now.reader:restore(origin)
    if not query then
      return
    end
    searches[buffer] = searches[buffer] or {}
    searches[buffer][key] = { query = query, backward = backward }
    local match = now.document:find(query, { from = from, backward = backward, count = count })
    if match then
      land(now, query, match)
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
    return match and ctx:motion(match, "character", "exclusive") or ctx:no_target()
  end
  if match then
    land(ctx, previous.query, match)
  end
  report(previous.query, match, backward)
end

---Ask for text and move to its next match in the document.
function M.forward(ctx)
  if reader(ctx) then
    open(ctx, false)
  end
end

---Ask for text and move to its previous match in the document.
function M.backward(ctx)
  if reader(ctx) then
    open(ctx, true)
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
