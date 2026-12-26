-- A resource owns snapshots and mappings. A slot owns reading positions,
-- including the last position in each projection it has shown.
return function(lent, entry_for)
  local api, ui = {}, naive.ui
  local keys = lent.reader_keys
  require("naive.text_keys")(keys)
  -- Consume edit attempts before workspace fallbacks (notably interrupt).
  keys.normal.x, keys.normal.i, keys.visual.x = "ignore", "ignore", "ignore"
  keys.motions.za = "fold"
  keys.operators.d, keys.operators.c = "delete", "change"
  local vertical = { down = true, up = true, row_down = true, row_up = true, first = true, last = true, unit = true }
  local models = setmetatable({}, { __mode = "k" })
  local slots, presented, serial = {}, {}, 0

  local function model(buffer)
    local data = assert(models[buffer], "unknown buffer")
    assert(not data.entry.disposed, "resource disposed")
    return data
  end

  local function id(value)
    assert(type(value) == "string" and value ~= "", "expected a nonempty string ID")
    return value
  end

  local function replace(buffer, items)
    local data, snapshot, seen = model(buffer), {}, {}
    for _, item in ipairs(items) do
      local key, lines, ids = id(item.id), {}, {}
      assert(not seen[key], "duplicate item ID")
      seen[key] = true
      for _, line in ipairs(item.lines) do
        local name = id(line.id)
        assert(not ids[name], "duplicate line ID")
        ids[name] = true
        assert(type(line.text) == "string" and utf8.len(line.text) and not line.text:find("[\r\n]"),
          "expected a UTF-8 source line")
        assert(line.style == nil or type(line.style) == "string", "expected a highlight name")
        lines[#lines + 1] = { id = name, text = line.text, style = line.style }
      end
      assert(#lines > 0, "expected at least one line")
      snapshot[#snapshot + 1] = { id = key, lines = lines }
    end
    data.items, data.revision = snapshot, data.revision + 1
    ui.redraw()
    return data.revision
  end

  function api.get_or_create(resource, key)
    local entry = entry_for(resource)
    assert(not entry.disposed, "resource disposed")
    entry.buffers = entry.buffers or {}
    if entry.buffers[id(key)] then return entry.buffers[key] end
    local data = { entry = entry, resource = resource, key = key, items = {}, revision = 0,
      replace = replace, maps = { n = {}, x = {} } }
    local buffer = setmetatable({}, {
      __index = function(_, name)
        if name == "resource" or name == "key" or name == "revision" or name == "replace" then return data[name] end
      end,
      __newindex = function() error("read-only buffer handle") end,
    })
    models[buffer], entry.buffers[key] = data, buffer
    return buffer
  end

  function api._map(mode, keys, callback, opts)
    local data = model(opts.buffer)
    assert(not callback or type(callback) == "function", "expected a function")
    assert(not opts.target or opts.target == "item", "expected item target")
    local printable = keys:gsub("<leader>", "")
    assert(keys ~= "" and not keys:find("%c") and (keys == "<CR>" or not printable:find("<[^>]+>")),
      "expected printable keys, <leader> or <CR>")
    local modes = type(mode) == "table" and mode or { mode }
    assert(#modes > 0, "expected at least one mode")
    for _, name in ipairs(modes) do assert(data.maps[name], "expected n or x") end
    for _, name in ipairs(modes) do
      local layer = data.maps[name]
      layer[keys] = callback and { callback = callback, target = opts.target }
      data.map_revision = (data.map_revision or 0) + 1
    end
    ui.redraw()
  end

  function ui.document(spec)
    id(spec.key)
    model(spec.buffer)
    spec.kind = "document"
    return spec
  end

  local function position(row)
    if row then return { item = row.item, line = row.line, byte = row.byte } end
  end

  -- A layout contains only data. Never retain the renderer or action
  -- closures of an earlier scene. A fold changes just this reader's layout.
  local function layout(data, width, folds)
    local source = lent.source()
    local rows, by_id, lines, logical = {}, {}, {}, {}
    for _, item in ipairs(data.items) do
      local item_lines = {}
      lines[item.id] = item_lines
      for n, line in ipairs(item.lines) do
        if n > 1 and folds[item.id] then break end
        logical[#logical + 1] = { item = item.id, line = line.id, text = line.text }
        local wraps = lent.wrap_source(line.text, width, source)
        item_lines[line.id] = wraps
        for _, row in ipairs(wraps) do
          serial = serial + 1
          row.item, row.line, row.style = item.id, line.id, line.style
          row.number = #logical
          row.id, row.index = serial, #rows + 1
          rows[row.index], by_id[serial] = row, row
        end
      end
    end
    return { source = source, logical = logical, revision = data.revision, width = width, rows = rows, by_id = by_id, lines = lines }
  end

  local function locate(view, pos)
    local item = pos and view.lines[pos.item]
    local wraps = item and item[pos.line]
    if not wraps then return end
    local lo, hi = 1, #wraps
    while lo < hi do
      local mid = (lo + hi + 1) // 2
      if wraps[mid].byte <= pos.byte then lo = mid else hi = mid - 1 end
    end
    return wraps[lo].index
  end

  -- Refresh may reorder unrelated items. Only keep a selection if every
  -- covered line survives, in order, with the same source bytes.
  local function unchanged(prior, view, at, start)
    local before = prior.layout
    if not at or not prior.marked then return false end
    local a, b = before.rows[prior.index].number, before.by_id[prior.marked].number
    local c, d = view.rows[at].number, view.rows[start].number
    if b - a ~= d - c then return false end
    for i = math.min(a, b), math.max(a, b) do
      local old, new = before.logical[i], view.logical[i + c - a]
      if old.item ~= new.item or old.line ~= new.line or old.text ~= new.text then return false end
    end
    return true
  end

  local function copy(view, rows)
    local text, previous = {}, nil
    for _, row in ipairs(rows) do
      if previous and (previous.item ~= row.item or previous.line ~= row.line) then text[#text + 1] = "\n" end
      local source = view.logical[row.number].text
      local following = view.rows[row.index + 1]
      local last = following and following.number == row.number and following.byte or #source
      text[#text + 1], previous = source:sub(row.byte + 1, last), row
    end
    return table.concat(text)
  end

  function ui._document(node, host, key, width, height, cursor, anchor, wheel)
    local buffer = node.buffer
    local data = model(buffer)
    local slot = slots[key]
    local prior = slot and slot.readers[buffer] or {}
    local folds, view = prior.folds or {}, prior.layout
    local active = presented[key]
    if not active or active.buffer ~= buffer or prior.fold_changed or not view or view.width ~= width or view.revision ~= data.revision then
      view = layout(data, width, folds)
    end
    local rows = view.rows
    -- Adopt pending motion only from this reader's last published rows.
    local old, mark = prior.cursor, prior.anchor
    if prior.layout and prior.layout.by_id[cursor] then
      if cursor ~= prior.selected then old = prior.layout.by_id[cursor] end
      if anchor ~= prior.marked then mark = prior.layout.by_id[anchor] end
    end
    local motion = prior.motion
    if motion then old, mark = motion.cursor, motion.anchor end
    local at, start = locate(view, old), locate(view, mark)
    -- If an edit shortened a line, keep a valid grapheme boundary.
    local function clamp(pos, index)
      if not index then return end
      local row = rows[index]
      if pos.byte == row.byte then return row end
      local result = position(row)
      result.byte = lent.source_byte(view.source, index, pos.byte)
      return result
    end
    if start and (prior.fold_changed or prior.layout.revision ~= view.revision)
      and not unchanged(prior, view, at, start) then
      -- Never export a range covering replacement text.
      start = nil
    end
    if at then old = clamp(old, at) end
    mark = clamp(mark, start)
    if not at then
      start = nil
      if old and view.lines[old.item] then
        for i, row in ipairs(rows) do
          if row.item == old.item then at = i break end
        end
      end
      at = at or math.min(prior.index or 1, #rows)
      old = rows[at]
    end
    local last_top = math.max(1, #rows - height + 1)
    local previous_top = locate(view, prior.top)
    local top = math.min(previous_top or 1, last_top)
    local scrolling = wheel and wheel ~= 0
    if scrolling then top = math.max(1, math.min(last_top, top + wheel)) end
    if start and (scrolling or (prior.scrolled and not motion and cursor == prior.selected)) then
      -- The active end may be offscreen until the next keyboard motion.
      scrolling = true
    elseif scrolling and at > 0 then
      local visible = math.max(top, math.min(top + height - 1, at))
      if visible ~= at then at, old = visible, rows[visible] end
    else
      top = math.max(1, math.min(top, at), at - height + 1)
    end
    -- A wider row can start before the original viewport byte. Keep
    -- that byte so narrowing again restores the same portion of the line.
    local origin = top == previous_top and clamp(prior.top, top) or rows[top]
    local state = motion or prior
    local reader = {
      shape = start and state.shape, column = state.column or false, find = state.find,
      goal = state.goal, display = state.display,
      cursor = position(old), anchor = start and position(mark), top = position(origin), index = at,
      selected = rows[at] and rows[at].id, marked = start and rows[start].id, layout = view, folds = folds, scrolled = scrolling and start ~= nil,
    }
    if reader.cursor then reader.cursor.index = at end
    if reader.anchor then reader.anchor.index = start end
    if not motion and (scrolling or cursor ~= prior.selected or view ~= prior.layout) then
      reader.goal = nil
    end
    serial = serial + 1
    local generation = active and active.buffer == buffer and active.revision == data.revision
      and active.map_revision == data.map_revision
      and active.reader.selected == reader.selected and active.reader.marked == reader.marked
      and not motion and not wheel and active.reader.shape == reader.shape
      and active.reader.layout == view and active.generation or serial
    local frame = {
      generation = generation, map_revision = data.map_revision, revision = data.revision,
      host = host, key = key, buffer = buffer, reader = reader,
    }
    local spec = {
      generation = generation, items = rows, active = reader.selected, anchor = reader.marked,
      keys = {}, normal_keys = {}, visual_keys = {}, top = top - 1, document = frame,
    }
    function spec.render(row, flags)
      local result = { { ui.span(row.text, row.style) } }
      if reader.anchor or (flags.selected and reader.column) then
        result.cells = lent.source_paint(view.source, reader, row.index, flags.focused)
      end
      return result
    end

    local function valid()
      return not reader.motion and not reader.fold_changed and presented[key] == frame and frame.revision == data.revision
        and frame.map_revision == data.map_revision and not data.entry.disposed
    end
    function spec.copy(selected)
      if not valid() then return end
      if reader.anchor and selected[1] and selected[1].index == math.min(at, start)
        and selected[#selected].index == math.max(at, start) then
        return lent.source_copy(view.source, reader)
      end
      return copy(view, selected)
    end
    local function invoke(mapping, row)
      if not valid() or not mapping then return end
      if mapping.target and (not row or row.id ~= reader.selected) then return end
      local win = host and naive.windows.get(host)
      if host and not win then return end
      local target = position(reader.cursor)
      if target then target.revision = frame.revision end
      mapping.callback { buffer = buffer, host = host or "root", window = win, mount = node.key,
        target = target, shape = reader.shape, cursor = position(reader.cursor), anchor = position(reader.anchor), top = position(reader.top) }
    end
    function spec.on_activate(row, column)
      if not valid() then return end
      if not row then return end
      if column then ui.set_cursor(key, row.id); return row.id end
      local focused = ui.cursor()
      if focused and focused.list == key and focused.id == row.id and row.id == reader.selected then
        if focused.anchor ~= reader.marked then return end
        invoke(data.maps[reader.marked and "x" or "n"]["<CR>"], row)
      end
    end

    spec.keys["<CR>"] = spec.on_activate

    function spec.input(sequence, row)
      if not valid() or not row or row.id ~= reader.selected then return end
      local result = lent.source_input(view.source, reader, sequence)
      if not valid() then return end
      if result and result.callback then return result.callback() end
      if sequence == "za" then
        folds[row.item] = not folds[row.item]
        reader.fold_changed = true
        return
      end
      if not result then return end
      local modal = naive.modal
      if result.put then
        local value = modal.get(result.register)
        local policy = modal.list.spec
        if value then policy.put(value, result.before, result.put) else policy.missing() end
        return
      end
      if not result.cursor then reader.find = result.find; return end
      local function resolve(pos)
        if not pos then return end
        local point = position(rows[pos.index])
        point.byte = pos.byte
        return point
      end
      result.cursor, result.anchor = resolve(result.cursor), resolve(result.anchor)
      result.column = reader.column or result.anchor ~= nil or (result.target and not vertical[result.target])
      reader.motion = result
      if result.text then
        local value = { text = result.text, kind = result.kind, session = naive.windows.session() }
        modal.yank(value, result.register)
        require("naive.clipboard").yanked(value, result.register)
        result.text = nil
      end
    end

    local bound = {}
    local function bind(keys)
      if keys == "<CR>" or bound[keys] then return end
      bound[keys] = true
      local sequence = keys:gsub("<leader>", function() return naive.g.mapleader end)
      spec.keys[sequence] = function(row)
        if not valid() then return end
        local visual = ui.cursor().anchor ~= nil
        local mapping = data.maps[visual and "x" or "n"][keys]
        if mapping then invoke(mapping, row)
        else spec.input(sequence, row) end
      end
      if data.maps.n[keys] then spec.normal_keys[#spec.normal_keys + 1] = sequence end
      if data.maps.x[keys] then spec.visual_keys[#spec.visual_keys + 1] = sequence end
    end
    for keys in pairs(data.maps.n) do bind(keys) end
    for keys in pairs(data.maps.x) do bind(keys) end
    return spec
  end

  -- Commit only mounts from the last successful pass. A hidden host still
  -- owns its slots, but no action can use its old presentation.
  local function publish(live, drawn, frames, mounted, visible, composed)
    presented = {}
    for _, frame in ipairs(frames) do
      local key, host = frame.key, frame.host
      local slot = slots[key]
      if not slot or slot.resource ~= live[host] then slot = { host = host, resource = live[host], readers = {} } end
      slot.readers[frame.buffer] = frame.reader
      slots[key], presented[key] = slot, frame
      visible[frame.buffer.resource] = true
    end
    local pins = {}
    for key, slot in pairs(slots) do
      -- No layout was published during cover or error recovery. Real window
      -- closure still releases every slot even if the root keeps failing.
      local closed = slot.host and live[slot.host] ~= slot.resource
      local removed = composed and (not slot.host or drawn[slot.host]) and not presented[key]
      if closed or removed then
        slots[key] = nil
      else
        for buffer in pairs(slot.readers) do
          pins[buffer.resource], mounted[buffer.resource] = true, model(buffer).entry
        end
      end
    end
    return pins
  end

  local function dispose(entry)
    for _, buffer in pairs(entry.buffers or {}) do
      local data = models[buffer]
      data.maps, data.items = {}, {}
    end
    entry.buffers = nil
  end

  return { api = api, buffer = function(value) if models[value] then return value end end,
    publish = publish, dispose = dispose }
end
