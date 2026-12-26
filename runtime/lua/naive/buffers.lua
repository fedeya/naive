-- A resource owns snapshots and mappings. A slot owns reading positions,
-- including the last position in each projection it has shown.
return function(lent, entry_for)
  local api, ui = {}, naive.ui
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

  local function invalidate()
    local pending = lent.pending()
    if pending then pending.redraw = true end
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
    invalidate()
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
    for _, name in ipairs(type(mode) == "table" and mode or { mode }) do
      local layer = assert(data.maps[name], "expected n or x")
      layer[keys] = callback and { callback = callback, target = opts.target }
      data.map_revision = (data.map_revision or 0) + 1
    end
    invalidate()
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

  -- Resolve a source position to the last wrap starting at or before it.
  local function locate(rows, pos)
    if not pos then return end
    local found
    for i, row in ipairs(rows) do
      if row.item == pos.item and row.line == pos.line and row.byte <= pos.byte then found = i end
    end
    return found
  end

  local function copy(rows)
    local text, previous = {}, nil
    for _, row in ipairs(rows) do
      if previous and (previous.item ~= row.item or previous.line ~= row.line) then text[#text + 1] = "\n" end
      text[#text + 1], previous = row.text, row
    end
    return table.concat(text)
  end

  function ui._document(node, host, key, width, height, cursor, anchor, wheel)
    local buffer = node.buffer
    local data = model(buffer)
    local slot = slots[key]
    local prior = slot and slot.readers[buffer] or {}
    local folds, rows, by_id = prior.folds or {}, {}, {}
    for _, item in ipairs(data.items) do
      for n, line in ipairs(item.lines) do
        if n > 1 and folds[item.id] then break end
        for _, row in ipairs(lent.wrap_source(line.text, width)) do
          serial = serial + 1
          row.item, row.line, row.style = item.id, line.id, line.style
          row.id, row.index = serial, #rows + 1
          rows[row.index], by_id[serial] = row, row
        end
      end
    end
    -- Row IDs are frame local. Only adopt movement from the same reader.
    local old, mark = prior.cursor, prior.anchor
    if prior.by_id and prior.by_id[cursor] then
      if cursor ~= prior.selected then old = prior.by_id[cursor] end
      if anchor ~= prior.marked then mark = prior.by_id[anchor] end
    end
    local at, start = locate(rows, old), locate(rows, mark)
    -- If an edit shortened a line, keep a valid grapheme boundary.
    local function clamp(pos, index)
      if not index then return end
      local row = rows[index]
      if pos.byte == row.byte then return row end
      local result = position(row)
      result.byte = row.byte + lent.source_byte(row.text, pos.byte - row.byte)
      return result
    end
    if at then old = clamp(old, at) end
    mark = clamp(mark, start)
    if not at then
      start = nil
      for i, row in ipairs(rows) do
        if old and row.item == old.item then at = i break end
      end
      at = at or math.min(prior.index or 1, #rows)
      old = rows[at]
    end
    if wheel and wheel ~= 0 and #rows > 0 then
      at = math.min(#rows, math.max(1, at + wheel))
      old = rows[at]
    end
    local top = math.min(locate(rows, prior.top) or 1, at, math.max(1, #rows - height + 1))
    top = math.max(1, top, at - height + 1)
    local reader = {
      cursor = position(old), anchor = start and position(mark), top = position(rows[top]), index = at,
      selected = rows[at] and rows[at].id, marked = start and rows[start].id, by_id = by_id, folds = folds,
    }
    local active = presented[key]
    serial = serial + 1
    local generation = active and active.buffer == buffer and active.revision == data.revision
      and active.map_revision == data.map_revision
      and active.generation or serial
    local frame = {
      generation = generation, map_revision = data.map_revision, revision = data.revision,
      host = host, key = key, buffer = buffer, reader = reader,
    }
    local spec = {
      generation = generation, items = rows, active = reader.selected, anchor = reader.marked,
      keys = {}, normal_keys = {}, visual_keys = {}, cursor_row = math.max(0, at - top), document = frame,
    }
    function spec.render(row)
      return { { ui.span(row.text, row.style) } }
    end

    local function valid()
      return presented[key] == frame and frame.revision == data.revision
        and frame.map_revision == data.map_revision and not data.entry.disposed
    end
    function spec.copy(selected)
      if valid() then return copy(selected) end
    end
    local function invoke(mapping, row)
      if not valid() or not mapping then return end
      if mapping.target and (not row or row.id ~= reader.selected) then return end
      local win = host and naive.windows.get(host)
      if host and not win then return end
      local target = position(reader.cursor)
      if target then target.revision = frame.revision end
      mapping.callback { buffer = buffer, host = host or "root", window = win, mount = node.key,
        target = target, cursor = position(reader.cursor), anchor = position(reader.anchor), top = position(reader.top) }
    end
    function spec.on_activate(row, column)
      if not valid() then return end
      if column then return row.id end
      local focused = ui.cursor()
      if focused and focused.list == key and focused.id == row.id and row.id == reader.selected then
        invoke(data.maps.n["<CR>"], row)
      end
    end

    local function move(row, step)
      local i = row.index
      repeat i = i + step until not rows[i] or rows[i].line ~= row.line or rows[i].item ~= row.item
      if not rows[i] then return row.id end
      while rows[i].byte > 0 do i = i - 1 end
      return rows[i].id
    end
    local defaults = {
      j = function(row) return move(row, 1) end,
      k = function(row) return move(row, -1) end,
      za = function(row) folds[row.item] = not folds[row.item] end,
    }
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
        elseif defaults[keys] and row then return defaults[keys](row) end
      end
      if data.maps.n[keys] or defaults[keys] then spec.normal_keys[#spec.normal_keys + 1] = sequence end
      if data.maps.x[keys] or defaults[keys] then spec.visual_keys[#spec.visual_keys + 1] = sequence end
    end
    for keys in pairs(defaults) do bind(keys) end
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
