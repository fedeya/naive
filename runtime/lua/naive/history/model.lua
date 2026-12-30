local ui = require("naive.ui")
local maps = require("naive.history.maps").install
local materialize = require("naive.history.turns")
local publish = require("naive.history.paging").publish
local formatted = require("naive.history.render").formatted
local stream = require("naive.history.stream")
local close = stream.close
local suspend = stream.suspend

local models = setmetatable({}, { __mode = "k" })

--- Return how many turns loaded above the ones on screen since the last sync.
local function shift(state, total)
  local last = state.order and state.order[#state.order]
  if last and last.run then
    for index = total, last.index + 1, -1 do
      local turn = naive.sessions.turns(state.session, { last = 1, items = 0, through = index })[1]
      if turn.run == last.run then
        return index - last.index
      end
    end
  end
  return 0
end

local function sync(state, widths, views, sizes, version)
  if not state.initialized then
    maps(state)
    state.close = function()
      suspend(state)
    end
    naive.transcript._invalidators[state.buffer] = state.close
    naive.resources.on(state.buffer.resource, "dispose", function()
      suspend(state)
      state.image_cache, state.image_order = {}, {}
      naive.transcript._invalidators[state.buffer] = nil
      require("naive.objects")._attach(state.buffer, nil)
      models[state.buffer] = nil
    end)
    state.initialized = true
  end
  state.columns, state.wider = widths[1], { table.unpack(widths, 2) }
  local width = table.remove(widths)
  local api = naive.transcript
  local changed = state.version ~= version or state.actions ~= api.actions or state.suspended
  local resized = state.sizes ~= sizes
  state.suspended = nil
  state.sizes = sizes
  state.width, state.extra, state.version, state.actions = width, widths, version, api.actions
  state.snapshot = naive.sessions.list({ id = state.session })[1]
  local total = state.snapshot.loaded_turns
  state.total = total
  state.retry = false
  if total == 0 then
    local turns, reason = naive.sessions.turns(state.session, { last = 0 })
    local row
    if turns then
      local function welcome(columns)
        local function centered(id, label, tone)
          local left = math.max(0, (columns - naive.str.width(label)) // 2)
          return { id = id, text = label, style = tone, prefix = ui.span(string.rep(" ", left)) }
        end
        return {
          id = "status",
          foldable = false,
          padding_top = math.min(255, math.max(0, (views[1].height - 2) // 2)),
          lines = {
            centered("title", "the terminal is dead.", "muted"),
            centered("subtitle", "yet here you are.", "accent"),
          },
        }
      end
      row = welcome(state.columns)
      if #state.wider > 0 then
        row.by_width = {}
        for _, columns in ipairs(state.wider) do
          row.by_width[columns] = welcome(columns)
        end
      end
    elseif reason and reason ~= "loading" then
      state.retry = true
      row =
        formatted("status", nil, "Could not load history. Press Enter to retry.\n" .. reason:gsub("%c", " "), "warning")
    else
      row = formatted("status", nil, "Loading history…", "muted")
    end
    row.foldable = false
    state.at, state.turns, state.offsets, state.pending = {}, {}, {}, false
    return publish(state, { { rows = { row } } })
  end
  local at, order, by_run, offsets, changes = {}, {}, {}, {}, {}
  local pending = false
  for _, job in pairs(state.jobs) do
    job.live = false
  end
  local moved = shift(state, total)
  local cache = {}
  local function accept(t)
    at[t.index] = t
    if not by_run[t.run] then
      order[#order + 1] = t
      by_run[t.run], offsets[t.run] = t, t.offsets
      if t.pending then
        pending = true
      end
      if state.turns[t.run] ~= t then
        changes[#changes + 1] = t
      end
      for _, key in ipairs(t.jobs) do
        state.jobs[key].live = true
      end
    end
  end
  local function include(index)
    return at[index] or materialize(state, index, changed, resized, accept, cache)
  end
  local function fill(index, step, left)
    while index >= 1 and index <= total and left > 0 do
      local t = include(index)
      if t.pending and not t.active then
        break
      end
      left = left - t.height
      index = index + step
    end
  end
  for _, view in ipairs(views) do
    local read = ui.document_state(view.key)
    if read and read.buffer ~= state.buffer then
      read = nil
    end
    local function owner(point)
      local row = point and state.rows[state.index[point.item]]
      if row and row.deferred then
        local near = (state.tops[view.key] or total) < row.first and row.first or row.last
        return math.min(near + moved, total)
      end
      local t = point and state.owner[point.item]
      return t and t.index and t.index + moved
    end
    local height = view.height + 6
    local top = read and owner(read.top) or state.saved[view.key]
    view.top = top or total
    state.tops[view.key] = view.top
    local cursor = read and owner(read.cursor)
    local anchor = read and owner(read.anchor)
    fill(total, -1, height)
    if top and top <= total and (not read or not read.follow) then
      include(top)
      if not read or not read.top_index or read.top_index <= height or top > 1 and state.at and state.at[top - 1] then
        fill(top - 1, -1, height)
      end
      fill(top + 1, 1, height)
    end
    if cursor and cursor <= total and read and not read.follow then
      include(cursor)
    end
    if anchor and cursor then
      for i = math.min(anchor, cursor), math.min(total, math.max(anchor, cursor)) do
        include(i)
      end
    end
    local target = state.targets[view.key]
    if target and target <= total then
      view.top = target
      include(target)
      fill(target - 1, -1, height)
      fill(target + 1, 1, height)
    end
  end
  if state.expanded then
    for _, t in ipairs(state.order) do
      if t.index <= total then
        include(t.index)
      end
    end
    state.expanded = nil
  end
  state.targets = {}
  table.sort(order, function(a, b)
    return a.index < b.index
  end)
  local stable = state.order and #order == #state.order
  for n, t in ipairs(order) do
    if not stable or state.order[n].run ~= t.run then
      stable = false
      break
    end
  end
  publish(state, order, stable and changes or nil)
  state.turns, state.offsets, state.at = by_run, offsets, at
  for key, job in pairs(state.jobs) do
    if not job.live then
      close(state, job)
      state.jobs[key] = nil
    end
  end
  state.pending = pending
  if pending and not state.timer then
    local function redraw()
      state.timer = nil
      ui.redraw()
    end
    state.timer = redraw
    naive.defer(10, redraw)
  end
end

local function prepare(state, widths, views)
  table.sort(widths)
  for i = #widths, 2, -1 do
    if widths[i] == widths[i - 1] then
      table.remove(widths, i)
    end
  end
  local sizes = table.concat(widths, ",")
  local api = naive.transcript
  local version = api._version(state.render)
  local revision, history = naive.sessions.revisions(state.session)
  local dirty = state.expanded
    or state.pending
    or state.suspended
    or state.sizes ~= sizes
    or state.actions ~= api.actions
    or state.version ~= version
    or next(state.targets)
    or state.revision ~= revision
    or state.history_revision ~= history
    or #state.views ~= #views
  if not dirty then
    for i, view in ipairs(views) do
      local before = state.views[i]
      if before.key ~= view.key or before.height ~= view.height then
        dirty = true
        break
      end
      if #state.order < state.total then
        local read = ui.document_state(view.key)
        local top = read and read.buffer == state.buffer and read.top and state.owner[read.top.item]
        if
          not top
          or top.index ~= before.top
          or not read.follow and read.top_index <= view.height + 6 and top.index > 1 and not state.at[top.index - 1]
          or not read.follow and top.index < state.total and not state.at[top.index + 1]
        then
          dirty = true
          break
        end
      end
    end
  end
  if not dirty then
    return
  end
  sync(state, widths, views, sizes, version)
  state.revision, state.history_revision = revision, history
  state.views = views
end

local function get(buffer, render, window, session)
  local state = models[buffer]
  if not state then
    local api = naive.transcript
    state = {
      buffer = buffer,
      render = render,
      window = window,
      session = session,
      turns = {},
      targets = {},
      tops = {},
      saved = {},
      index = {},
      rows = {},
      jobs = {},
      image_cache = {},
      image_order = {},
      active = 0,
    }
    state.prepare = function(widths, draw, views)
      state.draw = draw
      state.margin = math.min(api.gutter, api.blocks.message and api.blocks.message.margin or api.gutter)
      prepare(state, widths, views)
    end
    models[buffer] = state
  end
  return state
end

return { get = get }
