local ui = require("naive.ui")
local maps = require("naive.history.maps")
local model = require("naive.history.model")
local paging = require("naive.history.paging")
local suspend = require("naive.history.stream").suspend
local ensure = maps.ensure
local visible = maps.visible

local projections = setmetatable({}, { __mode = "k" })

---Whether this client just sent its draft as a new turn or into the running one.
---Schedules, delegated tasks and other clients leave the draft alone.
local function sent(session, before)
  return before.has_draft
    and not session.has_draft
    and (session.loaded_turns > before.loaded_turns or before.steerable and session.busy and not session.steerable)
end

local IMAGE_CACHE_LIMIT = 64

local function cached_image_rows(state, image, slot, cell)
  local key = table.concat({ slot.width, slot.height, cell and cell.width or 1, cell and cell.height or 2 }, ":")
  local cache, order = state.image_cache, state.image_order
  local sizes = cache[image]
  local lines = sizes and sizes[key]
  if lines then
    for i = #order, 1, -1 do
      local entry = order[i]
      if entry[1] == image and entry[2] == key then
        if i < #order then
          table.remove(order, i)
          order[#order + 1] = entry
        end
        break
      end
    end
    return lines
  end
  lines = ui.image_rows(image, slot, cell)
  if not sizes then
    sizes = {}
    cache[image] = sizes
  end
  sizes[key] = lines
  order[#order + 1] = { image, key }
  while #order > IMAGE_CACHE_LIMIT do
    local evicted = table.remove(order, 1)
    local bucket = cache[evicted[1]]
    if bucket then
      bucket[evicted[2]] = nil
      if not next(bucket) then
        cache[evicted[1]] = nil
      end
    end
  end
  return lines
end

return function(area, opts)
  local api = naive.transcript
  local render = opts.render or area.window.projection or api.render
  projections[render] = projections[render] or api._version(render)
  local projection = "custom/" .. projections[render] .. "/" .. area.window.id
  for _, key in ipairs { "full", "compact", "summary", "minimal" } do
    if render == api.views[key] and (not api.actions or api.actions == require("naive.links")._shared) then
      projection = key
      break
    end
  end
  local buffer = naive.buffers.get_or_create(area.session.conversation, "history/" .. projection)
  local win = area.window
  local state = model.get(buffer, render, win.id, area.session.id)
  local function decorate(pos, _, cell)
    local row = state.rows[state.index[pos.item]]
    if not row then
      return
    end
    if pos.media and row.thumbnails then
      local graphics = {}
      for _, slot in ipairs(pos.media) do
        local image = row.thumbnails[slot.id]
        if image then
          local lines = cached_image_rows(state, image, slot, cell)
          local strip = lines[slot.row]
          if strip then
            graphics[#graphics + 1] = { column = slot.column, pixels = strip.pixels }
          end
        end
      end
      return { graphics = graphics }
    end
    if row.background then
      return { background = row.background, extend = row.extend }
    end
  end
  local key = win:key("naive.history")
  state.saved[key] = win.saved_turn
  local function set_turn(index, selection)
    if index > state.total or selection and selection > state.total then
      return false
    end
    return ui.document_action(key, function(ctx)
      ensure(state, ctx.document, index, selection or index)
      local t = state.at[index]
      if not t then
        return
      end
      local at = visible(ctx, t, false, state)
      if not at then
        return
      end
      if selection then
        local from = state.at[selection]
        local start
        if index >= selection then
          start, at = visible(ctx, from, false, state), visible(ctx, t, true, state)
        else
          start = visible(ctx, from, true, state)
        end
        if start and at then
          ctx.reader:move(at, { anchor = start, shape = "line" })
        end
      else
        state.targets[key] = index
        ctx.reader:move(at, { center = true })
      end
    end)
  end
  local function indicator(snapshot, cursor, anchor, following, explicit)
    local turn = cursor and state.owner[cursor.item]
    local mark = anchor and state.owner[anchor.item]
    snapshot.following = following
    snapshot.cursor = (mark or not following and explicit) and turn and turn.index or nil
    snapshot.selection_start = mark and mark.index
    return turn
  end
  local function reading(snapshot)
    local read = ui.document_state("@window:" .. snapshot.id .. ":naive.history")
    if not read or read.buffer ~= buffer then
      return
    end
    local turn = indicator(snapshot, read.cursor, read.anchor, read.follow or read.rows <= read.height, read.explicit)
    local source = turn and turn.sources and turn.sources[read.cursor.item]
    snapshot.anchor_turn = turn and turn.index
    snapshot.anchor_item = source and source.item
    snapshot.anchor_key = source and source.key
  end
  local margin = math.min(api.gutter, api.blocks.message and api.blocks.message.margin or api.gutter)
  local function search_folds()
    local folds, parents = {}, {}
    for _, row in ipairs(state.rows) do
      if row.parent then
        folds[row.parent], parents[row.id] = false, row.parent
      end
    end
    return folds, parents
  end
  local jump
  local shown = win.state.history_buffer
  if shown and shown.resource == buffer.resource and not win.state.history_views[buffer] then
    jump = { from = shown }
  end
  local read = ui.document_state(key)
  if area.owns_draft and area.session.busy and read and read.buffer == buffer and not read.anchor then
    local before = win.state.session
    local known = before and before.id == area.session.id
    if known and (not before.busy and read.rows <= read.height or sent(area.session, before)) then
      jump = { follow = true }
    end
  end
  local function presented()
    local data = win.state
    data.reading, data.set_turn = reading, set_turn
    data.history_views = data.history_views or {}
    data.history_views[buffer] = true
    data.history_buffer, data.session = buffer, area.session
    data.screen_height = area.window.context.height
  end
  local function position(id, byte)
    local turn = state.owner[id]
    local source = turn and turn.sources and turn.sources[id]
    if source and not turn.pending then
      return { turn = turn.index, item = source.item, offset = (source.base or 0) + byte }
    end
  end
  local function restore(saved)
    local turn = state.at[saved.turn]
    if turn and turn.pending then
      return nil, true
    end
    if not turn or not turn.sources then
      return
    end
    local jump
    for _, row in ipairs(turn.owned_rows or turn.rows) do
      local src = turn.sources[row.id]
      if src and src.item == saved.item and (src.base or 0) <= saved.offset then
        jump = { item = row.id, top_offset = saved.offset - (src.base or 0) }
        if row.parent then
          jump.folds = {}
          local parent = row.parent
          while parent do
            jump.folds[parent] = false
            parent = state.rows[state.index[parent]].parent
          end
        end
      end
    end
    return jump
  end
  local doc = win:view(ui.document {
    navigate = jump,
    key = "naive.history",
    margin = margin,
    on_present = presented,
    on_hidden = function()
      suspend(state)
    end,
    position = position,
    restore = restore,
    search_folds = search_folds,
    layout_key = function(...)
      local snapshot = {}
      indicator(snapshot, ...)
      return require("naive.windows").position(snapshot)
    end,
    background = "base",
    load = function(...)
      paging.load(state, ...)
    end,
    search_pages = function(from, backward, selection)
      return paging.search(state, key, from, backward, selection)
    end,
    buffer = buffer,
    prepare = state.prepare,
    follow = true,
    cursorline = area.session.loaded_turns > 0,
    activate_on_click = true,
    on_link = api.on_click,
    decorate = decorate,
  })
  if not opts.footer or area.session.loaded_turns == 0 then
    return doc
  end
  local function footer(turn)
    turn.sessions = area.sessions
    turn.window_state = win.state
    local published = false
    turn.follow = nil
    local reading = ui.document_state(win:key("naive.history"))
    if reading and not reading.follow and reading.rows > reading.height then
      turn.follow = function()
        if not published then
          return
        end
        ui.document_action(win:key("naive.history"), function(ctx)
          ctx.reader:follow(true)
        end)
      end
    end
    local lines, delay = opts.footer(turn)
    published = lines and #lines > 0
    return lines, delay
  end
  return ui.column { doc, ui.text(footer, { context = "turn_footer", height = 1, dim_with = key }) }
end
