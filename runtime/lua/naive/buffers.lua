return function(lent, entry_for)
  local api, ui = {}, naive.ui
  api.prepare_item = lent.prepare_item
  api.markdown_blocks = lent.markdown_blocks
  function api.markdown(opts)
    lent.outside_render("naive.buffers.markdown")
    local worker = lent.markdown_stream(opts)
    return {
      append = function(_, text, actions, offset)
        lent.outside_render("appending Markdown")
        worker:append(text, actions, offset)
      end,
      resize = function(_, width, extra)
        lent.outside_render("resizing Markdown")
        worker:resize(width, extra)
      end,
      poll = function(_, index)
        lent.outside_render("publishing Markdown")
        return worker:poll(index or 1)
      end,
      close = function()
        lent.outside_render("closing Markdown")
        worker:close()
      end,
    }
  end
  local decorations = require("naive.ui.decorations")
  local keys = lent.reader_keys
  require("naive.text_keys")(keys)
  keys.normal.x, keys.normal.i, keys.visual.x = "ignore", "ignore", "ignore"
  keys.motions.za = "fold"
  keys.motions["<Down>"], keys.motions["<Up>"] = "row_down", "row_up"
  keys.motions["<C-f>"], keys.motions["<C-b>"] = "page_down", "page_up"
  keys.motions["<C-d>"], keys.motions["<C-u>"] = "half_page_down", "half_page_up"
  keys.operators.d, keys.operators.c = "delete", "change"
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

  local function replace(buffer, items)
    local data = model(buffer)
    data.revision = data.store:replace(items)
    data.replaced = data.revision
    ui.redraw()
    return data.revision
  end

  local function patch(buffer, base, ops)
    local data = model(buffer)
    if math.type(base) ~= "integer" or base ~= data.revision then return nil end
    local revision = data.store:patch(base, ops)
    if revision then
      data.revision = revision
      ui.redraw()
    end
    return revision
  end

  local function decorate(buffer, name, render, opts)
    lent.outside_render("changing document decorations")
    decorations.set(model(buffer), id(name), render, opts)
    ui.redraw()
  end

  local hooks, waiting = {}, {}
  function api.after_setup(run)
    lent.outside_render("naive.buffers.after_setup")
    assert(type(run) == "function")
    local hook = { run = run }
    hooks[#hooks + 1] = hook
    for buffer, data in pairs(models) do
      if data.ready and not data.entry.disposed then run(buffer) end
    end
    return function()
      lent.outside_render("removing a buffer setup hook")
      if not hook.run then return end
      hook.run = nil
      for i = 1, #hooks do
        if hooks[i] == hook then
          table.remove(hooks, i)
          break
        end
      end
    end
  end

  function lent.finish_buffers(value)
    for _, buffer in ipairs(waiting) do
      if not models[buffer].entry.disposed then
        if #hooks > 0 then
          local snapshot = {}
          for i = 1, #hooks do snapshot[i] = hooks[i] end
          for _, hook in ipairs(snapshot) do if hook.run then hook.run(buffer) end end
        end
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
    local data = { entry = entry, resource = resource, key = key, store = lent.document_store(), patch = patch, revision = 0, decorate = decorate,
      replace = replace, maps = { n = {}, x = {}, o = {} } }
    local buffer = setmetatable({}, {
      __index = function(_, name)
        if name == "resource" or name == "key" or name == "revision" or name == "replace" or name == "patch" or name == "decorate" then return data[name] end
      end,
      __newindex = function() error("read-only buffer handle") end,
    })
    waiting[#waiting + 1] = buffer
    models[buffer], entry.buffers[key] = data, buffer
    return buffer
  end

  function lent.map_buffer(mode, keys, callback, opts, motion)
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

  local mount
  function ui.document(spec)
    id(spec.key)
    model(spec.buffer)
    spec.kind, spec._mount = "document", mount
    return spec
  end

  local function position(row)
    if row then return { item = row.item, line = row.line, byte = row.byte, source_byte = row.source_byte } end
  end

  local updates = setmetatable({}, { __mode = "k" })
  local policies = setmetatable({}, { __mode = "k" })

  local function same(a, b)
    return a.item == b.item and a.line == b.line and a.byte == b.byte
  end

  local function spans(policy, a, b, shape)
    return policy.shape == shape
      and (same(a, policy.first) and same(b, policy.last) or same(a, policy.last) and same(b, policy.first))
  end

  local function exported(text)
    if type(text) == "string" and utf8.len(text) then return text end
  end

  function lent.commit_reader(ctx)
    local change = updates[ctx]
    if not change then return end
    updates[ctx] = nil
    local reader = change.reader
    local ready = change.live or function() return reader:valid() end
    if change.cursor and ready() then
      change.motion = {
        cursor = change.cursor, find = reader:state().find,
        extend = change.extend, center = change.center, anchor = change.anchor, shape = change.shape,
      }
    end
    if change.saved then
      policies[reader], change.saved = change.saved.policy, change.saved.native
    end
    if change.motion then policies[reader] = nil end
    reader:commit(change)
    if change.follow ~= nil then
      for _, frame in pairs(presented) do
        if frame.native == reader then frame.reader.follow = change.follow end
      end
    end
  end

  local function find(reader)
    if type(reader) ~= "table" then return presented[reader] end
    for _, frame in pairs(presented) do
      if frame.id == reader then return frame end
    end
  end

  function lent.resume_motion(ctx, result)
    if not result or result.kind ~= "motion" then return end
    local frame = find(ctx.reader.id)
    if frame and frame.valid() and frame.revision == ctx.revision and same(frame.reader.cursor, ctx.cursor) then
      return frame
    end
  end

  local function frame_state(frame, focused)
    local reader = frame.reader
    return { key = frame.key, window = frame.host, buffer = frame.buffer,
      focused = focused ~= nil and focused or frame.focused,
      explicit = reader.explicit, top_index = reader.top and reader.top.index,
      follow = reader.follow, top = position(reader.top),
      cursor = position(reader.cursor), anchor = position(reader.anchor), rows = reader.rows,
      width = frame.width, height = frame.height }
  end

  function ui.document_state(key)
    local frame
    local source = lent.staged_readers or presented
    if key == nil then
      for _, entry in pairs(source) do
        if entry.focused then frame = entry break end
      end
    elseif type(key) == "number" then
      for _, entry in pairs(source) do
        if entry.host == key then
          frame = entry
          if entry.focused then break end
        end
      end
      if not frame then
        local saved
        for _, slot in pairs(slots) do
          if slot.host == key and slot.last then
            saved = slot.last
            if slot.focused then break end
          end
        end
        if saved then
          local copy = {}
          for k, v in pairs(saved) do copy[k] = v end
          copy.focused = false
          return copy
        end
      end
    else
      frame = lent.staged_readers and lent.staged_readers[key] or find(key)
    end
    if frame then return frame_state(frame) end
  end

  function ui.document_row(reader, target)
    local frame = find(reader)
    if not frame or not frame.reader.top then return end
    local index
    if type(target) == "table" then
      index = frame.native:row_of(target)
    else
      local first = frame.native:bounds(target, 1)
      index = first and frame.native:locate(first)
    end
    if not index then return end
    local offset = index - frame.reader.top.index
    if offset >= 0 and offset < frame.height then
      return { x = frame.x, y = frame.y + offset, width = frame.width }
    end
  end

  ---Positions refer to the frame on screen, also while cursor changes of an
  ---earlier action wait for the next one. Content must be current.
  function ui.document_action(target, run)
    lent.outside_render("naive.ui.document_action")
    assert(lent.pending(), "call this function from an action callback")
    assert(type(run) == "function", "expected a function")
    local frame = find(target)
    if not frame then return false end
    if not frame.live() then return false, "stale" end
    local ctx = frame.context(frame.live)
    ctx.mode, ctx.count, ctx.count_given = ctx.anchor and "x" or "n", 1, false
    run(lent.key_context(ctx))
    if not frame.live() then return false, "stale" end
    lent.commit_reader(ctx)
    ui.redraw()
    return true
  end

  local resting, reported, scheduled
  local report
  ---Keep the first due time so that later frames cannot postpone the callback.
  local function schedule()
    if scheduled then return end
    scheduled = true
    naive.defer(0, report)
  end

  function report()
    scheduled = false
    local from, to = reported, resting
    if from and not (to and to.key == from.key and to.buffer == from.buffer) then
      reported = nil
      if to then schedule() end
      from.run(nil)
    elseif to and not (from and from.item == to.item) then
      reported = to
      to.run(to.item)
    end
  end

  ---Follow the cursor of the focused reader. Callbacks run as actions after the frame.
  local function rest(frame)
    local cursor = frame.focused and frame.on_move and frame.reader.cursor
    if cursor then
      resting = { key = frame.key, buffer = frame.buffer, item = cursor.item, run = frame.on_move }
    elseif resting and resting.key == frame.key then
      resting = nil
    end
    local now, last = resting, reported
    if (now and now.key) ~= (last and last.key) or now and (now.buffer ~= last.buffer or now.item ~= last.item) then
      schedule()
    end
  end

  ---A reader keeps its identity until its slot is released.
  local function retain(slot, frame)
    local buffer = frame.buffer
    slot.restoring = frame.restoring and buffer or nil
    slot.ids[buffer] = slot.ids[buffer] or {}
    slot.readers[buffer], frame.id = frame.native, slot.ids[buffer]
    slot.homes[buffer], slot.focused = frame.home, frame.focused
    slot.last = frame_state(frame)
  end

  local function search_pages(next_page, hidden, opts, query, from, frame, cell, doc)
    local left = opts.count or 1
    local search = { backward = opts.backward, case = opts.case, wrap = false }
    local seen = {}
    for items, wrapped, select_page in next_page do
      if wrapped and opts.wrap == false then break end
      if #items > 0 then
        local store, folds, parents = lent.document_store(), {}, {}
        store:replace(items)
        for _, item in ipairs(items) do
          if item.parent then folds[item.parent], parents[item.id] = false, item.parent end
        end
        local page = lent.mount_reader(store, nil, { width = frame.width, height = frame.height,
          cell = cell, navigate = { folds = folds } })
        if not from then
          local a, z = page:bounds(items[1].id, 0)
          from = opts.backward and z or a
          from.gap = opts.backward and "after" or "before"
        end
        while true do
          local match = page:search(query, search, from)
          if not match then break end
          if wrapped and seen[1] and same(match, seen[1].match) then
            local result = seen[(left - 1) % #seen + 1]
            result.match.wrapped = true
            result.select(doc)
            return result.match
          end
          match.wrapped = wrapped
          if parents[match.item] and hidden(match.item) then
            match.open = {}
            local id = parents[match.item]
            while id do match.open[id], id = false, parents[id] end
          end
          if left == 1 then
            select_page(doc)
            return match
          end
          seen[#seen + 1] = { match = match, select = select_page }
          left, from = left - 1, match
        end
        from = nil
      end
    end
    if #seen > 0 and opts.wrap ~= false then
      local result = seen[(left - 1) % #seen + 1]
      result.match.wrapped = true
      result.select(doc)
      return result.match
    end
  end

  local Frame = {}
  local callbacks = {}

  function Frame:__index(name)
    local method = callbacks[name]
    if not method then return Frame[name] end
    local function bound(...) return method(self, ...) end
    self[name] = bound
    return bound
  end

  function mount(node, host, key, opts)
    local buffer = node.buffer
    local data = model(buffer)
    local slot = slots[key]
    local staged = lent.staged_readers and lent.staged_readers[key]
    local prior = staged and staged.buffer == buffer and staged.native or slot and slot.readers[buffer]
    local jump = node.navigate
    local restoring
    if opts.saved and node.restore and not jump and (not prior or slot.restoring == buffer) then
      jump, restoring = node.restore(opts.saved)
    end
    if jump and jump.from and slot and (not prior or prior:requested(jump)) and slot.readers[jump.from] then
      prior, opts.transfer = slot.readers[jump.from], true
    end
    opts.follow, opts.navigate, opts.filter = node.follow, jump, node.filter
    local home = prior and slot.homes[buffer]
    if not home or home.item ~= node.home or not opts.focused and (slot.focused or not home.found) then
      opts.home = node.home
    end
    local view = lent.mount_reader(data.store, prior, opts)
    home = { item = node.home, found = node.home ~= nil and view:bounds(node.home, 1) ~= nil }
    local reader = view:state()
    local policy = prior and policies[prior]
    if policy and reader.anchor and not reader.moved then policies[view] = policy end
    local active = staged or presented[key]
    serial = serial + 1
    local generation = active and active.buffer == buffer and active:is_valid()
      and active.reader.selected == reader.selected and active.reader.marked == reader.marked
      and not opts.wheel and active.reader.shape == reader.shape
      and active.reader.token == reader.token and active.generation or serial
    local drag_id = active and active.buffer == buffer and active.replaced == data.replaced
      and active.map_revision == data.map_revision and active.filter == node.filter
      and not opts.wheel and active.drag_id or serial
    local frame = setmetatable({
      data = data, node = node, cell = opts.cell, native = view, maps = data.maps,
      decorate = node.decorate,
      decorations = data.layers,
      decoration_error = data.layers and decorations.report or nil,
      focus_on_click = node.focus_on_click ~= false,
      drag_id = drag_id, replaced = data.replaced, filter = node.filter,
      generation = generation, map_revision = data.map_revision, revision = data.revision,
      host = host, key = key, buffer = buffer, reader = reader,
      home = home, focused = opts.focused,
      on_present = node.on_present, on_hidden = node.on_hidden, on_move = node.on_move, restoring = restoring,
      x = opts.x, y = opts.y, width = opts.width, height = opts.height,
    }, Frame)
    if node.layout_key then
      frame.layout_key = node.layout_key(reader.cursor, reader.anchor, reader.follow or reader.rows <= frame.height, reader.explicit)
      frame.reflow = active and active.buffer == buffer and active.layout_key ~= frame.layout_key
    end
    return frame
  end

  function callbacks:publish()
    retain(slots[self.key], self)
    presented[self.key] = self
    rest(self)
  end

  function callbacks:row(i) return self.native:row(i) end

  function Frame:current()
    local data = self.data
    return presented[self.key] == self and self.revision == data.revision
      and self.map_revision == data.map_revision and not data.entry.disposed
  end

  function Frame:is_valid() return self.native:valid() and self:current() end
  callbacks.valid = Frame.is_valid
  function callbacks:live() return self.native:settled() and self:current() end

  function Frame:covered(a, b)
    local view = self.native
    local lines = {}
    for n = math.min(a, b), math.max(a, b) do
      local line = view:line(n)
      lines[#lines + 1] = { item = line.item, line = line.line, text = line.text }
    end
    return lines
  end

  function Frame:export(a, b)
    local node = self.node
    local text = node.export_lines(self:covered(a, b))
    if self:is_valid() then return exported(text) end
  end

  function Frame:structured(range, low, high, shape, text)
    local view = self.native
    local source = {
      buffer = self.buffer, revision = self.revision, first = position(range.first), last = position(range.last),
      shape = shape, text = text, lines = self:covered(view:row(low).number, view:row(high).number),
    }
    if range.validate and range.validate(source) ~= true then return end
    if not self:is_valid() then return end
    local result = range.export(source)
    if self:is_valid() then return exported(result) end
  end

  function Frame:export_selection(policy, text)
    local reader, view = self.reader, self.native
    if not spans(policy, reader.anchor, reader.cursor, reader.shape) then return end
    if not view:covers(policy.view, policy.first, policy.last) then return end
    local at, start = reader.cursor.index, reader.anchor.index
    return self:structured(policy.range, math.min(at, start), math.max(at, start), reader.shape, text)
  end

  function Frame:load(item, backward, count, offset)
    local node, data = self.node, self.data
    assert(node.load and self:is_valid() and lent.pending(), "cannot load a document page")
    local before = data.store:deferred()
    node.load(item, backward, count, offset)
    assert(data.store:deferred() < before, "page loader made no progress")
    assert(self.revision ~= data.revision, "page loader did not replace the deferred range")
    local prior = self.native
    local view = lent.mount_reader(data.store, prior, {
      width = self.width, height = self.height, cell = self.cell,
      filter = node.filter, follow = node.follow,
    })
    assert(not view:first(item), "page loader retained the unresolved range")
    local reader = view:state()
    if reader.anchor then policies[view] = policies[prior] end
    self.native, self.reader, self.revision = view, reader, data.revision
    retain(slots[self.key], self)
  end

  local function document_actions(frame, ctx, valid)
    local doc, node, data = ctx.document, frame.node, frame.data
    function doc:load(item, offset, count)
      frame:load(item, false, count or 1, offset or 0)
      if updates[ctx] then updates[ctx].reader = frame.native end
    end
    function doc:next_item(p, count)
      assert(valid(), "stale document")
      return frame.native:next_item(p, count)
    end
    function doc:item_bounds(item, count)
      assert(valid(), "stale document")
      return frame.native:bounds(item, count or 1)
    end
    function doc:slice(a, z)
      assert(valid(), "stale document")
      return frame.native:slice(a, z)
    end
    function doc:link(p)
      assert(valid(), "stale document")
      local at = p or frame.reader.cursor
      if not at then return nil end
      return frame.native:link_at(at)
    end
    function doc:line(p)
      assert(valid(), "stale document")
      local at = p or frame.reader.cursor
      if not at then return nil end
      return frame.native:line_text(at)
    end
    function doc:advance_bytes(p, bytes)
      assert(valid(), "stale document")
      assert(math.type(bytes) == "integer", "invalid offset")
      return frame.native:advance(p, bytes)
    end
    ---Restoring a view can close folds that are open on screen.
    local function hidden(item)
      return updates[ctx] and updates[ctx].saved or not frame.native:first(item)
    end
    function doc:find(query, opts)
      assert(valid(), "stale document")
      if node.search_pages then
        local from = opts and opts.from or frame.reader.cursor
        local pages = node.search_pages(from, opts and opts.backward, ctx.anchor ~= nil or ctx.mode == "o")
        if pages then return search_pages(pages, hidden, opts or {}, query, from, frame, frame.cell, doc) end
      end
      if node.search_folds and ctx.mode ~= "o" then
        local folds, parents = node.search_folds()
        if next(folds) then
          local all = lent.mount_reader(data.store, frame.native, { width = frame.width, height = frame.height,
            cell = frame.cell, filter = node.filter, navigate = { folds = folds } })
          local match = all:search(query, opts or {}, opts and opts.from or frame.reader.cursor)
          if match and parents[match.item] and hidden(match.item) then
            match.open = {}
            local id = parents[match.item]
            while id do match.open[id], id = false, parents[id] end
          end
          return match
        end
      end
      return frame.native:search(query, opts or {}, opts and opts.from)
    end
  end

  local function reader_actions(frame, ctx, valid, live, offset)
    local node = frame.node
    local access = { id = frame.id }
    local function writable()
      assert(valid() and lent.pending(), "expected an active reader action")
      if not updates[ctx] then updates[ctx] = { reader = frame.native, live = live } end
      return updates[ctx]
    end
    function access:copy()
      if not valid() or not frame.reader.anchor then return end
      if policies[frame.native] then return frame:export_selection(policies[frame.native], frame.native:copy()) end
      if node.export_lines and frame.reader.shape == "line" then
        local reader, view = frame.reader, frame.native
        return frame:export(view:row(reader.cursor.index).number, view:row(reader.anchor.index).number)
      end
      return frame.native:copy()
    end
    function access:jump(item)
      writable().destination = { item = id(item) }
    end
    function access:move(pos, opts)
      local change = writable()
      if pos.open then
        change.folds, change.destination, change.extend = pos.open, position(pos), opts and opts.extend
        return
      end
      offset(pos)
      change.cursor, access.result = position(pos), nil
      change.extend, change.center = opts and opts.extend, opts and opts.center
      change.cursor.index = frame.native:locate(pos)
      if opts and opts.anchor then
        offset(opts.anchor)
        change.anchor, change.shape = position(opts.anchor), opts.shape or "character"
        change.anchor.index = frame.native:locate(opts.anchor)
      end
    end
    function access:save()
      assert(valid(), "stale document")
      return { reader = frame.id, native = frame.native:save(), policy = policies[frame.native] }
    end
    function access:restore(saved)
      local change = writable()
      assert(type(saved) == "table" and saved.native and saved.reader == frame.id, "expected a saved view of this reader")
      change.saved, change.cursor, change.highlight, access.result = saved, nil, nil, nil
      local at, gap = frame.native:saved_cursor(saved.native)
      local origin = position(at)
      if origin then origin.gap = gap end
      return origin
    end
    function access:highlight(query, opts)
      local change = writable()
      change.highlight = false
      if query ~= nil then
        frame.native:check_highlight(query, opts or {})
        change.highlight = { query = query, case = opts and opts.case, style = opts and opts.style, keep = opts and opts.keep }
      end
    end
    function access:select(range)
      assert(not live, "select a range from a key mapping")
      local change = writable()
      assert(range.kind == "range", "expected ctx:range")
      change.cursor, access.result = nil, range
    end
    function access:reveal(pos)
      local change = writable()
      offset(pos)
      change.reveal = position(pos)
      change.reveal.index = frame.native:locate(pos)
    end
    function access:folded(item)
      assert(valid() and frame.native:first(item), "unknown or stale item")
      local change = updates[ctx]
      if change and change.folds and change.folds[item] ~= nil then return change.folds[item] end
      return (frame.native:fold(item))
    end
    function access:fold(item, closed)
      local change = writable()
      assert(frame.native:first(item) and type(closed) == "boolean", "expected item and fold state")
      local _, foldable = frame.native:fold(item)
      if not foldable then return end
      change.folds = change.folds or {}
      change.folds[item] = closed
    end
    function access:follow(value)
      assert(valid(), "stale document")
      if value ~= nil then
        assert(type(value) == "boolean", "expected a follow state")
        writable().follow = value
      end
      if updates[ctx] and updates[ctx].follow ~= nil then return updates[ctx].follow end
      return frame.reader.follow
    end
    function access:open_link(p)
      assert(valid(), "stale document")
      local at = p or frame.reader.cursor
      local link = at and frame.native:link_at(at)
      if not link or not node.on_link then return false end
      node.on_link(link)
      return true
    end
    return access
  end

  function callbacks:context(live)
    local valid = live or self.valid
    local reader = self.reader
    local target = position(reader.cursor)
    if target then target.revision = self.revision end
    local ctx = {
      buffer = self.buffer, host = self.host or "root", mount = self.node.key,
      window = self.host and lent.windows and naive.windows.get(self.host),
      key = self.key, revision = self.revision, document = {}, target = target, shape = reader.shape,
      cursor = position(reader.cursor), anchor = position(reader.anchor), top = position(reader.top),
    }
    local function offset(p)
      assert(valid(), "stale document")
      return self.native:offset(p)
    end
    document_actions(self, ctx, valid)
    ctx.reader = reader_actions(self, ctx, valid, live, offset)
    return ctx, offset
  end

  function callbacks:activate(row, column)
    local node, view, reader = self.node, self.native, self.reader
    if not self:is_valid() then return end
    if not row then return end
    if column then
      local link = node.on_link and view:link(row.id, column)
      if link then
        node.on_link(link, row, column)
        return
      end
      local pinned = reader.follow and node.focus_on_click ~= false
      if node.focus_on_click ~= false then ui.set_cursor(self.key, pinned and reader.selected or row.id) end
      local mapping = self.maps.n["<CR>"]
      local enters = node.activate_on_click and not row.filler and not reader.marked and mapping and mapping.target
      if enters then self:enter(mapping, row, column) end
      if pinned then view:commit { rest = row } end
      if enters then return end
      if node.focus_on_click ~= false or self.focused and reader.marked then
        return pinned and reader.selected or row.id
      end
      return
    end
    local focused = ui.cursor()
    if focused and focused.list == self.key and focused.id == row.id and row.id == reader.selected then
      if focused.anchor ~= reader.marked then return end
      local mapping = self.maps[reader.marked and "x" or "n"]["<CR>"]
      if mapping then self:enter(mapping) end
    end
  end

  function callbacks:drag(motion)
    local view, reader = self.native, self.reader
    if not self:is_valid() then return end
    policies[view] = nil
    motion.kind, motion.find = motion.shape, reader.find
    motion.anchor, motion.shape = nil, nil
    self:apply(motion)
    if reader.follow then view:commit { rest = motion.cursor } end
  end

  function callbacks:input(sequence, row, operator, resume, range)
    local view, reader = self.native, self.reader
    if not self:is_valid() or row and row.id ~= reader.selected then return end
    if sequence == "<Esc>" then
      view:commit { highlight = false }
      ui.redraw()
      return
    end
    local mapping = self.maps[reader.anchor and "x" or "n"][sequence]
    if mapping and type(mapping[2]) == "function" and not mapping.motion and not mapping.expr then
      self:enter(mapping)
      return
    end
    local result = lent.source_input(view, sequence)
    if result and result.follow and not result.cursor then
      view:commit { follow = true }
      ui.redraw()
      if resume then resume() end
      return
    end
    while result and result.load do
      self:load(result.load, result.backward, result.pages)
      view = self.native
      result = lent.source_input(view, sequence)
    end
    if not self:is_valid() then return end
    if sequence == "za" or result and result.fold then
      row = view:row(self.reader.cursor.index)
      if not row then return end
      local closed, foldable = view:fold(row.item)
      if not foldable then return end
      view:commit { folds = { [row.item] = not closed } }
      if resume then resume() end
      return
    end
    if result then self:apply(result, operator, resume, range) end
  end

  function Frame:apply(result, operator, resume, range)
    local node, view, reader = self.node, self.native, self.reader
    if result.put then
      if not naive.registers.put:has() then return end
      local event = naive.registers.put:run({
        value = naive.registers.get(result.register), register = result.register,
        before = result.before, count = result.put, session = naive.windows.session(), buffer = self.buffer,
      })
      if resume and not event.cancelled then resume() end
      return
    end
    if not result.cursor then view:find(result.find); return end
    local policy = range and range.export and range
    local selected = reader.anchor and policies[view]
    local last_row = result.last_row
    if result.text and (policy or selected) then
      if policy then
        local low, high, stop = view:locate(policy.first), view:locate(policy.last), policy.last.byte
        if low > high then low, high, stop = high, low, policy.first.byte end
        if policy.rule == "exclusive" and result.kind == "character" and stop == 0 then high = high - 1 end
        last_row = last_row or math.max(low, high)
        result.text = self:structured(policy, low, last_row, result.kind, result.text)
      else
        last_row = math.max(reader.cursor.index, reader.anchor.index)
        result.text = self:export_selection(selected, result.text)
      end
      if not result.text then return end
    elseif result.last_row and node.export_lines then
      result.text = self:export(view:row(result.cursor.index).number, view:row(result.last_row).number)
      if not result.text then return end
    end
    local partial = false
    if not operator and last_row then
      for i = result.cursor.index, last_row do
        if view:row(i).preview then partial = true; break end
      end
    end
    local motion = result
    if operator and result.text then
      motion = { shape = result.shape, find = result.find, goal = result.goal, display = result.display }
    end
    motion.cursor, motion.anchor = result.cursor, result.anchor
    if operator and result.text then
      operator(result)
      if self:is_valid() then view:commit { motion = motion } end
      return
    end
    if result.anchor and (policy or selected) then
      local first, last = position(view:row(result.anchor.index)), position(view:row(result.cursor.index))
      first.byte, last.byte = result.anchor.byte, result.cursor.byte
      if policy then
        policies[view] = { range = policy, view = view, first = first, last = last, shape = result.shape }
      elseif range and range.kind == "range"
        or not spans({ first = reader.anchor, last = reader.cursor, shape = reader.shape }, first, last, result.shape) then
        policies[view] = nil
      end
    end
    view:commit { motion = motion, follow = result.follow }
    if result.text then
      local session = naive.windows.session()
      naive.registers.set({ text = result.text, kind = result.kind, session = session }, result.register)
      naive.registers.yank:emit({
        text = result.text, kind = result.kind, register = result.register, partial = partial,
        session = session, buffer = self.buffer,
      })
      result.text = nil
    end
    if resume and not result.blocked then resume() end
  end

  function Frame:enter(mapping, row, column)
    local reader = self.reader
    local cb = mapping[2]
    if type(cb) ~= "function" then return end
    local ctx = self.context()
    if row then
      ctx.column = column
      ctx.cursor, ctx.target = position(row), position(row)
      ctx.target.revision = self.revision
    end
    ctx.mode, ctx.count, ctx.count_given = reader.marked and "x" or "n", 1, false
    local result = cb(lent.key_context(ctx))
    if not self:is_valid() then return end
    if not row and type(result) == "table" and result.kind == "motion" then
      ctx.reader:move(result.last, { extend = reader.anchor ~= nil })
    end
    lent.commit_reader(ctx)
    ui.redraw()
  end

  local active_buffers = {}
  local function publish(live, drawn, frames, mounted, visible, composed)
    local shown = {}
    presented = {}
    for _, frame in ipairs(frames) do
      shown[frame.buffer] = frame.on_hidden or false
      local key, host = frame.key, frame.host
      local slot = slots[key]
      if not slot or slot.resource ~= live[host] then
        slot = { host = host, resource = live[host], readers = {}, ids = {}, homes = {} }
      end
      retain(slot, frame)
      slots[key], presented[key] = slot, frame
      visible[frame.buffer.resource] = true
      rest(frame)
    end
    if composed then
      for buffer, close in pairs(active_buffers) do
        if close and shown[buffer] == nil then close() end
      end
      active_buffers = shown
      for _, frame in ipairs(frames) do
        if frame.on_present then frame.on_present() end
      end
      if resting and not presented[resting.key] then
        resting = nil
        schedule()
      end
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
      active_buffers[buffer] = nil
      data.maps, data.store, data.layers = {}, nil, nil
    end
    entry.buffers = nil
  end

  return { api = api, buffer = function(value) if models[value] then return value end end,
    publish = publish, dispose = dispose }
end
