return function(lent, entry_for)
  local api, ui = {}, naive.ui
  local keys = lent.reader_keys
  require("naive.text_keys")(keys)
  keys.normal.x, keys.normal.i, keys.visual.x = "ignore", "ignore", "ignore"
  keys.motions.za = "fold"
  keys.operators.d, keys.operators.c = "delete", "change"
  local vertical = { down = true, up = true, row_down = true, row_up = true, first = true, last = true, unit = true }
  local models = setmetatable({}, { __mode = "k" })
  local slots, presented, serial = {}, {}, 0

  function lent.reader_frame(generation)
    for _, frame in pairs(presented) do
      if generation == frame.generation and frame.valid() then return frame end
    end
  end

  local function model(buffer)
    local data = assert(models[buffer], "unknown buffer")
    assert(not data.entry.disposed, "resource disposed")
    return data
  end

  local function id(value)
    assert(type(value) == "string" and value ~= "", "expected a nonempty string ID")
    return value
  end

  local function span(part)
    if not part then return end
    assert(type(part.text) == "string" and utf8.len(part.text) and not part.text:find("[\r\n]"),
      "expected a UTF-8 source line")
    assert(part.style == nil or type(part.style) == "string", "expected a highlight name")
    return { text = part.text, style = part.style, bold = part.bold, italic = part.italic }
  end

  local function replace(buffer, items)
    local data, snapshot, seen = model(buffer), {}, {}
    for _, item in ipairs(items) do
      local key, lines, ids = id(item.id), {}, {}
      assert(not seen[key], "duplicate item ID")
      if item.parent then
        assert(seen[item.parent], "parent must precede its children")
        seen[item.parent].children = true
      end
      for _, line in ipairs(item.lines) do
        local name = id(line.id)
        assert(not ids[name], "duplicate line ID")
        ids[name] = true
        local source
        if line.spans then
          assert(not line.text, "supply text or spans")
          local parts, text = {}, {}
          for i, part in ipairs(line.spans) do
            parts[i], text[i] = span(part), part.text
          end
          source = { text = table.concat(text), spans = parts }
        else
          source = span(line)
        end
        assert(line.version == nil or type(line.version) == "string" or math.type(line.version) == "integer",
          "expected a string or integer version")
        source.id, source.version = name, line.version
        source.prefix, source.continuation, source.fill = span(line.prefix), span(line.continuation), span(line.fill)
        if source.continuation then
          assert(source.prefix and naive.str.width(source.prefix.text) == naive.str.width(source.continuation.text),
            "expected equal prefix widths")
        end
        if source.fill then
          assert(source.text == "" and naive.str.width(source.fill.text) == 1, "expected a one-cell fill on an empty line")
        end
        lines[#lines + 1] = source
      end
      assert(#lines > 0, "expected at least one line")
      if item.line_limit then
        assert(type(item.line_limit) == "function" and item.foldable == false, "expected a nonfolding placeholder")
        for _, line in ipairs(lines) do assert(line.text == "", "expected empty placeholder lines") end
      end
      local gutter = item.gutter or {}
      if item.gutter then
        local width = naive.str.width(gutter.open.text)
        for _, marker in pairs(gutter) do
          assert(naive.str.width(marker.text) == width, "expected equal gutter widths")
        end
      end
      local copy = { id = key, lines = lines, line_limit = item.line_limit, parent = item.parent, folded = item.folded == true,
        prefix = span(gutter.open), closed = span(gutter.closed), leaf = span(gutter.leaf),
        preview = span(item.preview), wrap_words = item.wrap_words == true, foldable = item.foldable ~= false }
      seen[key], snapshot[#snapshot + 1] = copy, copy
    end
    data.items, data.revision = snapshot, data.revision + 1
    ui.redraw()
    return data.revision
  end

  local hooks, waiting = {}, {}
  function naive.keymap.after_setup(run)
    lent.outside_render("naive.keymap.after_setup")
    assert(type(run) == "function")
    local hook = { run = run }
    hooks[#hooks + 1] = hook
    for buffer, data in pairs(models) do
      if data.ready and not data.entry.disposed then run(buffer) end
    end
    return function()
      lent.outside_render("removing a keymap setup hook")
      hook.run = nil
    end
  end

  function lent.finish_buffers(value)
    for _, buffer in ipairs(waiting) do
      if not models[buffer].entry.disposed then
        for _, hook in ipairs(hooks) do if hook.run then hook.run(buffer) end end
        models[buffer].ready = true
      end
    end
    waiting = {}
    return value
  end

  function api.get_or_create(resource, key)
    local entry = entry_for(resource)
    assert(not entry.disposed, "resource disposed")
    entry.buffers = entry.buffers or {}
    if entry.buffers[id(key)] then return entry.buffers[key] end
    local data = { entry = entry, resource = resource, key = key, items = {}, revision = 0,
      replace = replace, maps = { n = {}, x = {}, o = {} } }
    local buffer = setmetatable({}, {
      __index = function(_, name)
        if name == "resource" or name == "key" or name == "revision" or name == "replace" then return data[name] end
      end,
      __newindex = function() error("read-only buffer handle") end,
    })
    waiting[#waiting + 1] = buffer
    models[buffer], entry.buffers[key] = data, buffer
    return buffer
  end

  function api._map(mode, keys, callback, opts, motion)
    lent.outside_render("changing buffer mappings")
    local data = model(opts.buffer)
    assert(not opts.expr or type(callback) == "function", "expr mappings require a function")
    assert(not opts.target or opts.target == "item", "expected item target")
    local printable = keys:gsub("<leader>", "")
    assert(keys ~= "" and not keys:find("%c") and (keys == "<CR>" or keys == "<Tab>" or not printable:find("<[^>]+>")),
      "expected printable keys, <leader>, <Tab> or <CR>")
    local modes = type(mode) == "table" and mode or { mode }
    assert(#modes > 0, "expected at least one mode")
    for _, name in ipairs(modes) do assert(data.maps[name], "expected n, x or o") end
    for _, name in ipairs(modes) do
      local layer = data.maps[name]
      layer[keys] = callback and { [2] = callback, motion = motion, target = opts.target, expr = opts.expr, remap = opts.remap, [3] = opts.desc }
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

  local function fragments(line, source)
    if not line.spans then return end
    local part, base = 1, 0
    return function(spans, row, stop)
      local expanded = row.text ~= line.text:sub(row.byte + 1, stop)
      local drawn = 0
      while part <= #line.spans and base < stop do
        local run = line.spans[part]
        local last = base + #run.text
        if last > row.byte then
          local finish = math.min(stop, last)
          local edge = finish - row.byte
          if expanded then
            edge = finish == stop and #row.text or lent.display_byte(source, row.index, finish, row.text)
          end
          if edge then
            spans[#spans + 1] = { text = row.text:sub(drawn + 1, edge), style = run.style, bold = run.bold, italic = run.italic }
            drawn = edge
          end
        end
        if last > stop then break end
        base, part = last, part + 1
      end
    end
  end

  local function measure(item, width, cell)
    local count = item.line_limit(width, cell)
    assert(math.type(count) == "integer" and count >= 1 and count <= #item.lines, "invalid placeholder height")
    return count
  end

  local function layout(data, width, folds, cell, filter, previous, limits)
    local source = lent.source()
    local rows, by_id, lines, logical, first = {}, {}, {}, {}, {}
    local hidden, closed, rendered, starts, foldable = {}, {}, {}, {}, {}
    limits = limits or {}
    local function reuse(item, index, line)
      local number = previous.first[item.id] + index - 1
      lent.reuse_source(source, previous.source, number)
      logical[#logical + 1] = previous.logical[number]
      local wraps = {}
      lines[item.id][line.id] = wraps
      for i, old in ipairs(previous.lines[item.id][line.id]) do
        serial = serial + 1
        local row = { id = serial, index = #rows + 1, number = #logical, item = item.id, line = line.id,
          byte = old.byte, text = old.text, indent = old.indent, style = old.style, preview = old.preview }
        rows[row.index], wraps[i], by_id[serial] = row, row, row
        rendered[row.index] = previous.rendered[old.index]
      end
    end
    local function append(item)
      local item_lines = {}
      first[item.id], starts[item.id] = #logical + 1, #rows + 1
      lines[item.id] = item_lines
      local folded = folds[item.id]
      if folded == nil then folded = item.folded end
      folded = item.foldable and folded
      local prefix = item.prefix
      local gutter = prefix and math.min(math.max(0, width - 1), naive.str.width(prefix.text)) or 0
      local can_fold = item.children or #item.lines > 1
      local count = folded and 1 or #item.lines
      if item.line_limit then
        count = limits[item.id] or measure(item, width, cell)
        limits[item.id] = count
      elseif previous then
        for n = 1, count do reuse(item, n, item.lines[n]) end
        foldable[item.id], closed[item.id] = previous.foldable[item.id], folded
        return
      end
      for n = 1, count do
        local line = item.lines[n]
        local inset = line.prefix and naive.str.width(line.prefix.text) or 0
        if inset >= width - gutter then inset = 0 end
        local indent = gutter + inset
        local room = math.max(1, width - indent)
        local text, suffix = line.text
        if item.preview and folded then
          can_fold = can_fold or naive.str.width(text) > room
          if not can_fold and text:find("%c") then
            can_fold = #lent.wrap_source(text, room, lent.source(), item.wrap_words) > 1
          end
          if can_fold then
            suffix = item.preview
            local limit = math.max(1, room - naive.str.width(suffix.text))
            local cut = lent.wrap_source(text, limit, lent.source(), item.wrap_words)[2]
            if cut then text = text:sub(1, cut.byte) end
          end
        end
        logical[#logical + 1] = { item = item.id, line = line.id, text = text, version = line.version }
        local wraps = lent.wrap_source(text, room, source, item.wrap_words)
        if item.preview and #wraps > 1 then can_fold = true end
        item_lines[line.id] = wraps
        local add = fragments(line, source)
        for i, row in ipairs(wraps) do
          serial = serial + 1
          row.item, row.line, row.number = item.id, line.id, #logical
          row.id, row.index = serial, #rows + 1
          rows[row.index], by_id[serial] = row, row
          row.indent, row.style = indent, line.style
          row.preview = suffix ~= nil
          if add or indent > 0 or suffix or line.fill then
            local spans = {}
            rendered[row.index] = spans
            if gutter > 0 then
              local marker = not can_fold and item.leaf or folded and item.closed or prefix
              if n > 1 or i > 1 or naive.str.width(marker.text) > gutter then marker = ui.span((" "):rep(gutter)) end
              spans[1] = marker
            end
            if inset > 0 then
              spans[#spans + 1] = i == 1 and line.prefix or line.continuation or ui.span((" "):rep(inset))
            end
            if line.fill then
              spans[#spans + 1] = ui.span(line.fill.text:rep(room), line.fill.style)
            elseif add then
              add(spans, row, wraps[i + 1] and wraps[i + 1].byte or #text)
            else
              spans[#spans + 1] = ui.span(row.text, line.style)
            end
            if suffix then spans[#spans + 1] = suffix end
          end
        end
      end
      foldable[item.id] = item.foldable and can_fold
      closed[item.id] = folded
    end
    for _, item in ipairs(data.items) do
      local parent = item.parent
      if parent and (hidden[parent] or closed[parent]) then
        hidden[item.id] = hidden[parent] or parent
      elseif filter and not filter(item.id) then
        hidden[item.id] = parent or true
      else
        append(item)
      end
    end
    return { source = source, first = first, logical = logical, revision = data.revision, width = width,
      limits = limits, filter = filter,
      rows = rows, by_id = by_id, lines = lines, hidden = hidden, closed = closed, rendered = rendered, starts = starts, foldable = foldable }
  end

  local function remeasure(data, view, folds, cell)
    local limits, changed = {}, false
    for _, item in ipairs(data.items) do
      local old = view.limits[item.id]
      if old then
        local count = measure(item, view.width, cell)
        limits[item.id] = count
        if old ~= count then changed = true end
      end
    end
    if changed then return layout(data, view.width, folds, cell, view.filter, view, limits) end
    return view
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

  local function unchanged(prior, view, at, start)
    local before, state = prior.layout, prior.motion or prior
    if not at or not state.anchor then return false end
    local a = before.rows[locate(before, state.cursor)].number
    local b = before.rows[locate(before, state.anchor)].number
    local c, d = view.rows[at].number, view.rows[start].number
    if b - a ~= d - c then return false end
    for i = math.min(a, b), math.max(a, b) do
      local old, new = before.logical[i], view.logical[i + c - a]
      if old.item ~= new.item or old.line ~= new.line or old.text ~= new.text or old.version ~= new.version then return false end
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

  local updates = setmetatable({}, { __mode = "k" })
  function lent.commit_reader(ctx)
    local change = updates[ctx]
    if not change then return end
    updates[ctx] = nil
    local reader = change.reader
    if change.cursor and not reader.motion then
      reader.motion = { cursor = change.cursor, column = true, find = reader.find }
    end
    reader.reveal = change.reveal
    if change.folds then
      for item, closed in pairs(change.folds) do reader.folds[item] = closed end
      reader.fold_changed = true
    end
  end

  function ui.document_row(key, item)
    local frame = presented[key]
    if not frame then return end
    local row = frame.reader.layout.starts[item]
    if row and row >= frame.top and row < frame.top + frame.height then
      return { x = frame.x, y = frame.y + row - frame.top, width = frame.width }
    end
  end

  function ui._document(node, host, key, width, height, cursor, anchor, wheel, cell, x, y)
    local buffer = node.buffer
    local data = model(buffer)
    local slot = slots[key]
    local prior = slot and slot.readers[buffer] or {}
    local jump = node.navigate
    local requested = jump and jump ~= prior.navigation
    local from = requested and jump.from and slot and slot.readers[jump.from]
    if from then prior = from end
    local folds, view = prior.folds or {}, prior.layout
    if from or (requested and (jump.folds or jump.reset)) then
      folds = {}
      if not jump.reset then
        for k, v in pairs(prior.folds or {}) do folds[k] = v end
      end
      if from or jump.reset then view = nil end
      for k, v in pairs(jump.folds or {}) do
        assert(type(v) == "boolean", "expected a fold state")
        if folds[k] ~= v then view = nil end
        folds[k] = v
      end
    end
    local active = presented[key]
    local w, h = cell and cell.width, cell and cell.height
    if not active or active.buffer ~= buffer or prior.fold_changed or not view or view.width ~= width
      or view.revision ~= data.revision or view.filter ~= node.filter then
      view = layout(data, width, folds, cell, node.filter)
    elseif next(view.limits) and (prior.cell_width ~= w or prior.cell_height ~= h) then
      view = remeasure(data, view, folds, cell)
    end
    local rows = view.rows
    local old, mark = prior.cursor, prior.anchor
    if prior.layout and prior.layout.by_id[cursor] then
      if cursor ~= prior.selected then old = prior.layout.by_id[cursor] end
      if anchor ~= prior.marked then mark = prior.layout.by_id[anchor] end
    end
    local motion = prior.motion
    if motion then old, mark = motion.cursor, motion.anchor end
    if requested and view.starts[jump.item] then
      old, mark = rows[view.starts[jump.item]], nil
    end
    local function restore(pos)
      local index = locate(view, pos)
      if not index and pos and view.limits[pos.item] and prior.layout
        and prior.layout.revision == view.revision and prior.layout.limits[pos.item] then
        return view.starts[pos.item] + view.limits[pos.item] - 1
      end
      return index
    end
    local at, start = restore(old), restore(mark)
    local function clamp(pos, index)
      if not index then return end
      local row = rows[index]
      if pos.byte == row.byte then return row end
      local result = position(row)
      result.byte = lent.source_byte(view.source, index, pos.byte)
      return result
    end
    if start and (from or prior.fold_changed or prior.layout.filter ~= view.filter or prior.layout.revision ~= view.revision)
      and not unchanged(prior, view, at, start) then
      start = nil
    end
    if at then old = clamp(old, at) end
    mark = clamp(mark, start)
    if not at then
      start = nil
      if old then at = view.starts[view.hidden[old.item] or old.item] end
      at = at or math.min(prior.index or 1, #rows)
      old = rows[at]
    end
    local last_top = math.max(1, #rows - height + 1)
    local previous_top = restore(prior.top)
    local top = math.min(previous_top or 1, last_top)
    local scrolling = wheel and wheel ~= 0
    local reveal = restore(prior.reveal)
    if reveal then
      top = math.min(last_top, math.max(1, math.min(top, reveal), reveal - height + 1))
    end
    if scrolling then top = math.max(1, math.min(last_top, top + wheel)) end
    if reveal then
      scrolling = true
    elseif start and (scrolling or (prior.scrolled and not motion and cursor == prior.selected)) then
      scrolling = true
    elseif scrolling and at > 0 then
      local visible = math.max(top, math.min(top + height - 1, at))
      if visible ~= at then at, old = visible, rows[visible] end
    else
      top = math.max(1, math.min(top, at), at - height + 1)
    end
    local origin = top == previous_top and clamp(prior.top, top) or rows[top]
    local state = motion or prior
    local reader = {
      cell_width = w, cell_height = h,
      navigation = jump, shape = start and state.shape, column = state.column or false, find = state.find,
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
      x = x, y = y, width = width, height = height, top = top,
    }
    local spec = {
      generation = generation, items = rows, active = reader.selected, anchor = reader.marked,
      keys = {}, normal_keys = {}, visual_keys = {}, top = top - 1, document = frame,
    }
    function spec.render(row, flags)
      local result = { view.rendered[row.index] or { ui.span(row.text, row.style) } }
      if node.decorate then
        local style = node.decorate(position(row), width, cell)
        if style then
          local line = { table.unpack(result[1]) }
          line.background, line.graphics, line.pixels = style.background, style.graphics, style.pixels
          local following = rows[row.index + 1]
          if style.suffix and (not following or following.number ~= row.number) then
            line[#line + 1] = span(style.suffix)
          end
          result[1] = line
        end
      end
      if reader.anchor or (flags.selected and reader.column) then
        result.cells = lent.source_paint(view.source, reader, row.index, flags.focused)
        for k, x in pairs(result.cells) do result.cells[k] = x + row.indent end
      end
      return result
    end

    local function valid()
      return not reader.motion and not reader.fold_changed and presented[key] == frame and frame.revision == data.revision
        and frame.map_revision == data.map_revision and not data.entry.disposed
    end
    local function export(a, b)
      local lines = {}
      for n = math.min(a, b), math.max(a, b) do
        local line = view.logical[n]
        lines[#lines + 1] = { item = line.item, line = line.line, text = line.text }
      end
      local text = node.export_lines(lines)
      if valid() and type(text) == "string" then return text end
    end
    function spec.copy(selected)
      if not valid() then return end
      if reader.anchor and selected[1] and selected[1].index == math.min(at, start)
        and selected[#selected].index == math.max(at, start) then
        if node.export_lines and reader.shape == "line" then return export(rows[at].number, rows[start].number) end
        return lent.source_copy(view.source, reader)
      end
      return copy(view, selected)
    end
    frame.valid, frame.maps = valid, data.maps
    function frame.context()
      local target = position(reader.cursor)
      if target then target.revision = frame.revision end
      local win = host and lent.windows and naive.windows.get(host)
      local doc = {}
      local function line(p)
        assert(valid(), "stale document")
        local index = assert(locate(view, p), "unknown position")
        local n = rows[index].number
        local text = view.logical[n].text
        assert(math.type(p.byte) == "integer" and p.byte >= 0 and p.byte <= #text
          and utf8.offset(text, 0, p.byte + 1) == p.byte + 1, "invalid byte")
        return n
      end
      local function point(i, byte)
        local l = view.logical[i]
        if l then return { item = l.item, line = l.line, byte = byte or 0 } end
      end
      function doc:next_item(p, count)
        local n = line(p)
        for i = n+1, #view.logical do
          if view.logical[i].item ~= view.logical[i-1].item then
            count = count - 1
            if count == 0 then return point(i) end
          end
        end
      end
      function doc:item_bounds(item, count)
        assert(valid(), "stale document")
        local first = view.first[item]
        if not first then return end
        local after = self:next_item(point(first), count or 1)
        local last = after and line(after)-1 or #view.logical
        return point(first), point(last, #view.logical[last].text)
      end
      function doc:slice(a, z)
        local first, last = line(a), line(z)
        local parts, size = {}, last-first
        for i = first, last do
          local text = view.logical[i].text
          local lo, hi = i == first and a.byte or 0, i == last and z.byte or #text
          size = size + hi-lo
          assert(size <= 65536, "slice exceeds 64 KiB")
          parts[#parts+1] = text:sub(lo+1,hi)
        end
        return table.concat(parts, "\n")
      end
      function doc:advance_bytes(p, bytes)
        assert(math.type(bytes) == "integer" and math.abs(bytes) <= 65536, "invalid offset")
        local i, byte = line(p), p.byte + bytes
        while view.logical[i] do
          if byte < 0 then
            i = i-1
            if i == 0 then return end
            byte = byte + #view.logical[i].text + 1
          elseif byte > #view.logical[i].text then
            byte, i = byte - #view.logical[i].text - 1, i+1
          else
            local pos = point(i,byte)
            line(pos)
            return pos
          end
        end
      end
      local function offset(p)
        line(p)
        return lent.source_offset(view.source, locate(view,p), p.byte)
      end
      local ctx = { buffer = buffer, host = host or "root", window = win, mount = node.key,
        revision = frame.revision, document = doc, target = target, shape = reader.shape,
        cursor = position(reader.cursor), anchor = position(reader.anchor), top = position(reader.top) }
      local access = {}
      local function writable()
        assert(valid() and lent.pending(), "expected an active reader action")
        if not updates[ctx] then updates[ctx] = { reader = reader } end
        return updates[ctx]
      end
      function access:move(pos)
        local change = writable()
        offset(pos)
        change.cursor, access.result = position(pos), nil
      end
      function access:select(range)
        local change = writable()
        assert(range.kind == "range", "expected ctx:range")
        change.cursor, access.result = nil, range
      end
      function access:reveal(pos)
        local change = writable()
        offset(pos)
        change.reveal = position(pos)
      end
      function access:folded(item)
        assert(valid() and view.first[item], "unknown or stale item")
        local change = updates[ctx]
        if change and change.folds and change.folds[item] ~= nil then return change.folds[item] end
        return view.closed[item]
      end
      function access:fold(item, closed)
        local change = writable()
        assert(view.first[item] and type(closed) == "boolean", "expected item and fold state")
        if not view.foldable[item] then return end
        change.folds = change.folds or {}
        change.folds[item] = closed
      end
      ctx.reader = access
      return ctx, offset
    end
    function spec.on_activate(row, column)
      if not valid() then return end
      if not row then return end
      if column then
        ui.set_cursor(key, row.id)
        local mapping = data.maps.n["<CR>"]
        if node.activate_on_click and not reader.marked and mapping and mapping.target then
          frame.enter(mapping, row, column)
          return
        end
        return row.id
      end
      local focused = ui.cursor()
      if focused and focused.list == key and focused.id == row.id and row.id == reader.selected then
        if focused.anchor ~= reader.marked then return end
        local mapping = data.maps[reader.marked and "x" or "n"]["<CR>"]
        if mapping then frame.enter(mapping) end
      end
    end

    spec.keys["<CR>"] = spec.on_activate

    function spec.input(sequence, row, operator, resume)
      if not valid() or row and row.id ~= reader.selected then return end
      local result = lent.source_input(view.source, reader, sequence)
      if not valid() then return end
      if sequence == "za" or result and result.fold then
        row = rows[at]
        if not row or not view.foldable[row.item] then return end
        folds[row.item] = not view.closed[row.item]
        reader.fold_changed = true
        if resume then resume() end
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
      if result.last_row and node.export_lines then
        result.text = export(rows[result.cursor.index].number, rows[result.last_row].number)
        if not result.text then return end
      end
      local partial = false
      if not operator and result.last_row then
        for i = result.cursor.index, result.last_row do
          if rows[i].preview then partial = true; break end
        end
      end
      local motion = result
      if operator and result.text then
        motion = { shape = result.shape, find = result.find, goal = result.goal, display = result.display }
      end
      motion.cursor, motion.anchor = resolve(result.cursor), resolve(result.anchor)
      motion.column = reader.column or motion.anchor ~= nil or (result.target and not vertical[result.target])
      if operator and result.text then
        operator(result)
        if valid() then reader.motion = motion end
        return
      end
      reader.motion = motion
      if result.text then
        local value = { text = result.text, kind = result.kind, session = naive.windows.session() }
        modal.yank(value, result.register)
        require("naive.clipboard").yanked(value, result.register, partial)
        result.text = nil
      end
      if resume then resume() end
    end

    frame.input = spec.input
    function frame.enter(mapping, row, column)
      local cb = mapping[2]
      if type(cb) ~= "function" then return end
      local ctx = frame.context()
      if row then
        ctx.column = column
        ctx.cursor, ctx.target = position(row), position(row)
        ctx.target.revision = frame.revision
      end
      ctx.mode, ctx.count, ctx.count_given = reader.marked and "x" or "n", 1, false
      cb(lent.key_context(ctx))
      if valid() then lent.commit_reader(ctx) end
    end
    return spec
  end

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
