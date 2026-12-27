local ui = require("naive.ui")
local models = setmetatable({}, { __mode = "k" })
local function maps(state)
  local function map(mode, key, fn, target)
    naive.keymap.set(mode, key, fn, { buffer = state.buffer, target = target })
  end
  for _, key in ipairs { "i", "a", "I", "A" } do
    map("n", key, naive.sessions.edit)
  end
  map("n", "<CR>", function(ctx)
    if not ctx.cursor then
      return
    end
    if require("naive.subagents").enter() then
      return
    end
    local id = ctx.cursor.item
    if state.parents[id] then
      ctx.reader:fold(id, not ctx.reader:folded(id))
    end
  end, "item")
  map("n", "G", function(ctx)
    if not ctx.count_given then
      ctx.reader:follow(true)
      return ctx:handled()
    end
    return ctx:no_target()
  end)
  for key, step in pairs { ["[i"] = -1, ["]i"] = 1 } do
    map("n", key, function(ctx)
      local i = ctx.cursor and state.index[ctx.cursor.item]
      if not i then
        return ctx:no_target()
      end
      local count = ctx.count
      while state.rows[i + step] do
        i = i + step
        local row = state.rows[i]
        if row.foldable then
          local p = ctx.document:item_bounds(row.id)
          if p then
            count = count - 1
            if count == 0 then
              return ctx:motion(p, "line", "inclusive")
            end
          end
        end
      end
      return ctx:no_target()
    end)
  end
  for key, step in pairs { ["{"] = -1, ["}"] = 1, ["[t"] = -1, ["]t"] = 1 } do
    map({ "n", "x", "o" }, key, function(ctx)
      local i = ctx.cursor and state.index[ctx.cursor.item]
      if not i then
        return ctx:no_target()
      end
      local left = ctx.count
      local turn = state.owner[ctx.cursor.item]
      while state.rows[i + step] do
        i = i + step
        local id = state.rows[i].id
        local p = ctx.document:item_bounds(id)
        if p and (#key == 1 or turn ~= state.owner[id]) then
          turn = state.owner[id]
          left = left - 1
          if left == 0 then
            return ctx:motion(p, "line", "inclusive")
          end
        end
      end
      return ctx:no_target()
    end)
  end
  local function object(ctx)
    local turn = ctx.cursor and state.owner[ctx.cursor.item]
    if not turn or not turn.index then
      return ctx:no_target()
    end
    local first, last, covered = nil, nil, {}
    for n = turn.index, math.min(#state.order, turn.index + ctx.count - 1) do
      local t = state.order[n]
      if t.pending then
        return ctx:no_target()
      end
      covered[#covered + 1] = t
      for _, row in ipairs(t.rows) do
        local a, b = ctx.document:item_bounds(row.id)
        if a then
          first, last = first or a, b
        end
      end
    end
    if not first then
      return ctx:no_target()
    end
    return ctx:range(first, last, "line", "inclusive", {
      validate = function()
        local offset = covered[1].index
        for n, t in ipairs(covered) do
          if state.order[offset + n - 1] ~= t then
            return false
          end
        end
        return true
      end,
      export = function()
        local out = {}
        for _, t in ipairs(covered) do
          out[#out + 1] = "User: " .. t.prompt
          for _, item in ipairs(t.items) do
            if item.kind == "message" or item.kind == "prompt" then
              local text = table.concat(item.chunks)
              if text ~= "" then
                out[#out + 1] = (item.kind == "message" and "Assistant: " or "User: ") .. text
              end
            end
          end
        end
        return table.concat(out, "\n\n")
      end,
    })
  end
  for _, key in ipairs { "it", "at" } do
    map({ "x", "o" }, key, object)
  end
end

local function apply(rows, patch)
  local removed, updated = {}, {}
  for _, id in ipairs(patch.removed or {}) do
    removed[id] = true
  end
  for _, row in ipairs(patch.updated or {}) do
    updated[row.id] = row
  end
  for i = #rows, 1, -1 do
    local id = rows[i].id
    if removed[id] then
      table.remove(rows, i)
    elseif updated[id] then
      rows[i] = updated[id]
    end
  end
  for _, op in ipairs(patch.inserted or {}) do
    table.insert(rows, op.index, op.item)
  end
end

local function markdown(state, t, item, key, parent, add, gap, images)
  local api = naive.transcript
  local opts = { defer_layout = true, gap = gap, prefix = key .. "/md/", width = state.width, parent = parent }
  local job = state.jobs[key]
  if
    not job
    or job.chunks ~= item.chunks
    or job.parent ~= parent
    or job.version ~= state.version
    or job.actions ~= api.actions
  then
    if job and job.stream then
      job.stream:close()
    end
    job = {
      rows = job and job.rows or {},
      sent = 0,
      chunks = item.chunks,
      parent = parent,
      version = state.version,
      actions = api.actions,
    }
    state.jobs[key] = job
  end
  t.jobs[#t.jobs + 1] = key
  job.live = true
  local snapshot = not job.bytes or job.bytes == item.bytes
  if not job.stream and (item.bytes <= 1024 or (snapshot and item.bytes <= 8192)) then
    if job.bytes ~= item.bytes or job.gap ~= gap or job.width ~= state.width then
      local text = table.concat(item.chunks)
      opts.actions = api.actions and state.draw(api.actions, item.kind, text)
      job.rows = {}
      apply(job.rows, naive.buffers.markdown_blocks(text, opts))
      job.bytes, job.gap, job.width = item.bytes, gap, state.width
    end
  elseif not job.complete or job.complete ~= state.sizes or job.bytes ~= item.bytes then
    if not job.stream then
      job.stream = naive.buffers.markdown(opts)
      job.sent, job.tail, job.reset = 0, "", true
    end
    job.stream:resize(state.width, state.extra)
    if job.sent < #item.chunks then
      local delta = table.concat(item.chunks, "", job.sent + 1)
      local actions, offset
      if api.actions then
        local input
        if api.actions == require("naive.links")._shared then
          input = job.tail .. delta
          offset = item.bytes - #input
          job.tail = input:reverse():match("^[^\n]*"):reverse()
        else
          input = table.concat(item.chunks)
        end
        actions = state.draw(api.actions, item.kind, input)
      end
      job.stream:append(delta, actions, offset)
      job.sent = #item.chunks
    end
    local patch, done = job.stream:poll()
    if patch and (not job.reset or patch.inserted or done) then
      if job.reset then
        job.rows, job.reset = {}, false
      end
      apply(job.rows, patch)
    end
    if not done then
      t.pending = true
    elseif item.status ~= "running" then
      job.stream:close()
      job.stream, job.complete, job.bytes = nil, state.sizes, item.bytes
    end
  end
  local rows = job.rows
  for _, row in ipairs(rows) do
    add(row)
    images(row.end_byte)
  end
end

local function lines(text, style)
  if type(text) == "table" then
    return text
  end
  local result = {}
  for line in (text:gsub("\r", "") .. "\n"):gmatch("(.-)\n") do
    result[#result + 1] = { ui.span(line, style) }
  end
  return result
end

local function prompt_links(row, actions)
  if not actions or #actions == 0 then
    return
  end
  local start, i = 1, 1
  for _, line in ipairs(row.lines) do
    local source = line.spans[1].text
    local finish = start + #source
    local spans, at = {}, start
    local function part(stop, action)
      if stop <= at then
        return
      end
      local span = ui.span(source:sub(at - start + 1, stop - start), "text")
      span.action = action
      spans[#spans + 1] = span
      at = stop
    end
    while actions[i] and actions[i].first < finish do
      local a = actions[i]
      part(a.first)
      part(math.min(finish, a.last + 1), a.value)
      if a.last >= finish then
        break
      end
      i = i + 1
    end
    part(finish)
    if #spans > 0 then
      line.spans = spans
    end
    start = finish + 1
  end
end

local function project(state, t)
  local api = naive.transcript
  local width = state.width
  local view = { width = width, window = state.window, session = state.session }
  local prefix = t.run .. "/"
  local gap, after = 0, 0
  local current, anchor
  t.sources = {}
  local function add(row)
    if not row.block then
      row.gap = gap
    end
    gap = 0
    t.rows[#t.rows + 1] = row
    if current then
      t.sources[row.id] = { item = current, key = anchor }
    end
  end
  local function text(key, parent, body, style, guide)
    local row = { id = key, parent = parent, foldable = false, lines = {}, wrap_words = true }
    for n, line in ipairs(lines(body, style)) do
      if type(line) == "string" then
        line = { ui.span(line, style) }
      end
      row.lines[n] = { id = tostring(n), spans = line, prefix = guide }
    end
    if #row.lines > 0 then
      add(row)
    end
    return row
  end
  local function fold(key, parent, summary, closed)
    local row = text(key, parent, { summary })
    row.foldable, row.folded = true, closed
    row.gutter = { open = ui.span("▾ ", "muted"), closed = ui.span("▸ ", "muted"), leaf = ui.span("▸ ", "muted") }
  end
  local function media(key, parent, entry, body)
    local image = entry.thumbnail
    local spec = {
      width_px = image.width,
      height_px = image.height,
      max_columns = body.columns or 48,
      max_rows = body.rows or 10,
      alt = entry.alt or "[image]",
      action = entry.value,
    }
    add { id = key, parent = parent, foldable = false, lines = { { id = "image", media = spec } }, image = image }
  end
  local visit
  local function source(item, parent, composed)
    local kind = item.kind
    current = item.index
    local key = prefix .. "item/" .. #item.id .. ":" .. item.id
    local function read()
      return table.concat(item.chunks)
    end
    local v = { width = width, window = view.window, session = view.session, text = read, expanded = false }
    if not composed and api.items[kind] then
      local blocks = state.draw(api.items[kind], item, v)
      if blocks then
        return visit(blocks, parent, key .. "/", true)
      end
    end
    local style = api.blocks[kind] or {}
    if not parent then
      gap = math.max(after, style.before or 0)
      if kind == "prompt" then
        gap = (#t.rows == 0 and t.index == 1 and 0 or gap) + (style.top or 0)
      elseif after > 0 then
        gap = after
      end
      after = (style.after or 0) + (style.bottom or 0)
    end
    if kind == "prompt" then
      local pad = string.rep(" ", math.max(0, (style.margin or 0) + (style.padding or 0) - state.margin))
      local marker = style.prefix or ui.span("")
      local raw = read()
      local row = text(key, parent, raw, "text")
      if api.actions and api.actions ~= require("naive.links")._shared then
        prompt_links(row, state.draw(api.actions, kind, raw))
      end
      for n, line in ipairs(row.lines) do
        line.prefix = ui.span(
          pad .. (n == 1 and marker.text or string.rep(" ", naive.str.width(marker.text))),
          marker.style,
          marker.bold
        )
        line.continuation = ui.span(string.rep(" ", naive.str.width(line.prefix.text)))
      end
      row.background = style.background
      if item.status == "failed" or item.status == "declined" then
        text(key .. "/status", parent, "Send failed", "warning")
      end
      return
    end
    local body
    if kind ~= "message" then
      local renderer = api.renderers[kind] or api.renderers.tool
      local rendered = state.draw(renderer, item, v)
      local summary = rendered.summary
      if type(summary) == "string" then
        summary = { ui.span(summary) }
      end
      if summary[1] and summary[1].text:sub(1, 4) == "▸ " then
        summary[1] = ui.span(summary[1].text:sub(5), summary[1].style)
      end
      local closed = not (
        t.status == "working"
        and t.items[#t.items] == item
        and type(item.data) == "table"
        and item.data.thumbnail
      )
      for _, r in ipairs(t.requests or {}) do
        if kind == "edit" and r.kind == "approval" and (not r.data or not r.data.item or r.data.item == item.id) then
          closed = false
        end
      end
      fold(key, parent, summary, closed)
      parent = key
      v.expanded = true
      local expanded = state.draw(renderer, item, v)
      local open = expanded.summary
      if type(open) == "string" then
        open = { ui.span(open) }
      end
      if open[1] and open[1].text:sub(1, 4) == "▾ " then
        open[1] = ui.span(open[1].text:sub(5), open[1].style)
      end
      t.rows[#t.rows].expanded = open
      key = key .. "/body"
      body = expanded.body or rendered.body
    end
    body = body or (api.bodies[kind] and state.draw(api.bodies[kind], item, v)) or {}
    if type(body) == "string" then
      body = { format = body }
    end
    local format = body.format or api.formats[kind]
    if format == "image" then
      return media(key, parent, body, body)
    end
    local next_image = 1
    local function images(limit)
      while body.images and body.images[next_image] do
        local entry = body.images[next_image]
        if limit and (not entry.offset or entry.offset > limit) then
          break
        end
        media(key .. "/image/" .. next_image, parent, entry, body)
        next_image = next_image + 1
      end
    end
    if item.bytes > 0 then
      if format == "markdown" then
        markdown(state, t, item, key, parent, add, gap, images)
      elseif format == "diff" then
        text(key, parent, ui.diff(read(), nil, { logical = true }))
      elseif format == "search" then
        local rows, path = {}, nil
        for line in read():gmatch("[^\r\n]+") do
          local file, n, body = line:match("^(.-):(%d+):(.*)$")
          if file then
            if file ~= path then
              rows[#rows + 1] = { ui.span(file, "info") }
              path = file
            end
            rows[#rows + 1] = { ui.span(("%4d  "):format(n), "muted"), ui.span(body) }
          else
            rows[#rows + 1] = { ui.span(line) }
          end
        end
        local row = text(key, parent, rows, nil, ui.span("│ ", "muted"))
        if #rows > 0 then
          row.lines[#rows].prefix = ui.span("╰ ", "muted")
        end
      elseif format == "code" or format == "shell" then
        text(key, parent, naive.syntax.highlight(read(), body.language or "sh"))
      else
        text(key, parent, read())
      end
    end
    images()
  end
  function visit(nodes, parent, path, composed)
    for _, node in ipairs(nodes) do
      if not composed then
        current = nil
      end
      anchor = node.key
      if node.kind == "item" then
        source(node.source, parent, composed)
      elseif node.kind == "fold" then
        local key = path .. "fold/" .. node.key
        fold(key, parent, node.summary, true)
        visit(node.children, key, key .. "/", composed)
      elseif node.kind == "text" then
        local body = node.text
        if node.format == "markdown" and type(body) == "string" then
          body = ui.markdown(body, nil, { logical = true })
        end
        if type(body) == "table" then
          local clipped = {}
          for i, line in ipairs(body) do
            clipped[i] = type(line) == "string" and naive.str.truncate(line, width) or line
          end
          body = clipped
        end
        local row = text(path .. "text/" .. node.key, parent, body, nil, node.guide and ui.span("│ ", node.guide))
        if node.guide and #row.lines > 0 then
          row.lines[#row.lines].prefix = ui.span("╰ ", node.guide)
        end
      else
        error("Invalid transcript block")
      end
    end
  end
  local prompt = t.prompt_item
  prompt.index = 0
  prompt.chunks, prompt.bytes = { t.prompt }, #t.prompt
  local spec = setmetatable({ prompt = prompt, session = state.session }, { __index = t })
  visit(state.draw(state.render, spec, view), nil, prefix)
  if t.notice then
    text(prefix .. "notice", nil, t.notice, "warning")
  end
  if t.error then
    text(prefix .. "error", nil, t.error, "removed")
  end
end

local function publish(state, order)
  local rows, index, owner, parents = {}, {}, {}, {}
  local updated, removed, inserted, moved = {}, {}, {}, {}
  for _, t in ipairs(order) do
    for _, row in ipairs(t.rows) do
      local id = row.id
      assert(not index[id], "Repeated history item " .. id)
      rows[#rows + 1] = row
      index[id], owner[id] = #rows, t
      if row.parent then
        parents[row.parent] = true
      end
      local old = state.index[id]
      if not old then
        inserted[#inserted + 1] = { index = #rows, item = row }
      elseif state.rows[old] ~= row then
        updated[#updated + 1] = row
      end
    end
  end
  local retained = {}
  for _, row in ipairs(state.rows) do
    if not index[row.id] then
      removed[#removed + 1] = row.id
    else
      retained[#retained + 1] = row.id
    end
  end
  local i = 0
  for _, row in ipairs(rows) do
    if state.index[row.id] then
      i = i + 1
      if retained[i] ~= row.id then
        local j = i + 1
        while retained[j] ~= row.id do
          j = j + 1
        end
        table.insert(retained, i, table.remove(retained, j))
        moved[#moved + 1] = { id = row.id, index = i }
      end
    end
  end
  local ops = {}
  for k, v in pairs { updated = updated, removed = removed, inserted = inserted, moved = moved } do
    if #v > 0 then
      ops[k] = v
    end
  end
  if next(ops) then
    assert(state.buffer:patch(state.buffer.revision, ops))
  end
  state.rows, state.owner, state.order, state.index, state.parents = rows, owner, order, index, parents
end

local function sync(state, widths)
  if not state.initialized then
    maps(state)
    naive.resources.on(state.buffer.resource, "dispose", function()
      for _, job in pairs(state.jobs) do
        if job.stream then
          job.stream:close()
        end
      end
      if state.timer then
        naive.cancel_timer(state.timer)
      end
      models[state.buffer] = nil
    end)
    state.initialized = true
  end
  table.sort(widths)
  for i = #widths, 2, -1 do
    if widths[i] == widths[i - 1] then
      table.remove(widths, i)
    end
  end
  local sizes = table.concat(widths, ",")
  local width = table.remove(widths)
  local api = naive.transcript
  local version = api._version(state.render)
  local changed = state.version ~= version or state.sizes ~= sizes or state.actions ~= api.actions
  state.sizes = sizes
  state.width, state.extra, state.version, state.actions = width, widths, version, api.actions
  local turns, reason = naive.sessions.turns(state.session, { output = true, offsets = state.offsets })
  if not turns then
    return publish(
      state,
      { { rows = { { id = "status", lines = { { id = "status", text = reason or "Loading…" } } } } } }
    )
  end
  local order, by_run, offsets = {}, {}, {}
  local pending = false
  for _, job in pairs(state.jobs) do
    job.live = false
  end
  for _, t in ipairs(turns) do
    local old = state.turns[t.run]
    local sizes = { [1] = t.structure }
    local dirty = not old or old.structure ~= t.structure or old.status ~= t.status or old.prompt ~= t.prompt
    for n, item in ipairs(t.items) do
      item.index = n
      local before = old and old.items[n]
      if not before or before.revision ~= item.revision then
        dirty = true
      end
      local size = item.offset + #item.text
      local chunks = item.offset > 0 and before.chunks or {}
      if #item.text > 0 then
        chunks[#chunks + 1] = item.text
      end
      item.bytes, item.chunks, item.text = size, chunks, nil
      sizes[item.id] = size
    end
    if not dirty and not old.pending and not changed and old.index == t.index then
      t = old
      for _, key in ipairs(t.jobs) do
        state.jobs[key].live = true
      end
    else
      t.rows, t.jobs = {}, {}
      local ok, err = pcall(project, state, t)
      if not ok then
        t.rows = {
          {
            id = t.run .. "/warning",
            lines = {
              {
                id = "error",
                text = "Lua · " .. tostring(err):match("[^\n]+"):gsub("^.-:%d+: ", ""),
                style = "warning",
              },
            },
          },
        }
        local function fallback(id, body)
          local row = { id = t.run .. "/raw/" .. id, lines = {} }
          for i, line in ipairs(lines(body)) do
            row.lines[i] = { id = tostring(i), spans = line }
          end
          t.rows[#t.rows + 1] = row
        end
        fallback("prompt", "› " .. t.prompt)
        for i, item in ipairs(t.items) do
          fallback(i, table.concat(item.chunks))
        end
      end
      if t.pending then
        pending = true
      end
      if not dirty then
        old.pending, old.rows, old.jobs, old.sources = t.pending, t.rows, t.jobs, t.sources
        t = old
      end
    end
    t.index = #order + 1
    order[t.index], by_run[t.run], offsets[t.run] = t, t, sizes
  end
  publish(state, order)
  state.turns, state.offsets = by_run, offsets
  for key, job in pairs(state.jobs) do
    if not job.live then
      if job.stream then
        job.stream:close()
      end
      state.jobs[key] = nil
    end
  end
  if pending and not state.timer then
    state.timer = naive.defer(10, function()
      state.timer = nil
      ui.redraw()
    end)
  end
end

return function(area, opts)
  local api = naive.transcript
  local render = opts.render or area.window.projection or api.render
  local projection = "custom/" .. api._version(render)
  if api.actions and api.actions ~= require("naive.links")._shared then
    projection = projection .. "/" .. area.window.id
  end
  for key, fn in pairs(api.views) do
    if render == fn then
      projection = key
      break
    end
  end
  local buffer = naive.buffers.get_or_create(area.session.conversation, "history/" .. projection)
  local win = area.window
  local state = models[buffer]
  if not state then
    state = {
      buffer = buffer,
      render = render,
      window = win.id,
      session = area.session.id,
      turns = {},
      index = {},
      rows = {},
      jobs = {},
    }
    state.prepare = function(widths, draw)
      state.draw = draw
      sync(state, widths)
    end
    models[buffer] = state
  end
  local picture, strips, previous
  local function decorate(pos, width, cell)
    local row = state.rows[state.index[pos.item]]
    if not row then
      return
    end
    if row.image then
      local spec = row.lines[1].media
      if picture ~= row or previous + 1 ~= pos.row_index then
        picture = row
        strips = ui.image_rows(row.image, math.min(width, spec.max_columns), spec.max_rows, cell)
      end
      previous = pos.row_index
      return strips[pos.row_index]
    end
    if row.code then
      return { background = "code" }
    end
    if row.background then
      return { background = row.background }
    end
  end
  local key = win:key("naive.history")
  win.state.set_turn = function(index, selection)
    local t = state.order and state.order[index]
    if not t or not t.rows[1] then
      return false
    end
    return ui.document_action(key, function(ctx)
      local at = ctx.document:item_bounds(t.rows[1].id)
      if not at then
        return
      end
      local from = selection and state.order[selection]
      if from then
        local start = ctx.document:item_bounds(from.rows[1].id)
        ctx.reader:move(at, { anchor = start, shape = "line" })
      else
        ctx.reader:move(at, { center = true })
      end
    end)
  end
  win.state.reading = function(snapshot)
    local read = ui.document_state("@window:" .. snapshot.id .. ":naive.history")
    if not read or read.buffer ~= buffer then
      return
    end
    snapshot.following = read.follow or read.rows <= read.height
    local turn = read.cursor and state.owner[read.cursor.item]
    local mark = read.anchor and state.owner[read.anchor.item]
    local source = turn and turn.sources and turn.sources[read.cursor.item]
    snapshot.cursor = not read.follow and turn and turn.index or snapshot.cursor
    snapshot.selection_start = mark and mark.index
    snapshot.anchor_turn = turn and turn.index
    snapshot.anchor_item = source and source.item
    snapshot.anchor_key = source and source.key
  end
  state.margin = math.min(api.gutter, api.blocks.message and api.blocks.message.margin or api.gutter)
  local function search_folds()
    local folds, parents = {}, {}
    for _, row in ipairs(state.rows) do
      if row.parent then
        folds[row.parent], parents[row.id] = false, row.parent
      end
    end
    return folds, parents
  end
  win.state.history_views = win.state.history_views or {}
  local jump
  if not win.state.history_views[buffer] then
    jump = win.state.history_buffer and { from = win.state.history_buffer }
    win.state.history_views[buffer] = true
  end
  local read = ui.document_state(win:key("naive.history"))
  if
    area.owns_draft
    and area.session.busy
    and not win.state.busy
    and read
    and read.buffer == buffer
    and not read.anchor
    and read.rows <= read.height
  then
    jump = { follow = true }
  end
  if win.following then
    win.state.paused_during_run = nil
  elseif area.session.busy or win.state.busy then
    win.state.paused_during_run = true
  end
  win.state.busy = area.session.busy
  win.state.history_buffer = buffer
  local doc = win:view(ui.document {
    navigate = jump,
    key = "naive.history",
    margin = state.margin,
    search_folds = search_folds,
    buffer = buffer,
    prepare = state.prepare,
    follow = true,
    cursorline = false,
    activate_on_click = true,
    on_link = api.on_click,
    decorate = decorate,
  })
  if not opts.footer or not area.session.active then
    return doc
  end
  local height = 2
  if not area.session.busy and opts.footer == require("naive.components.activity") then
    local waits = require("naive.components.waits") {
      session = area.session.id,
      sessions = area.sessions,
      width = win.width,
      height = win.height,
    }
    if waits then
      height = #waits
    elseif win.following or not win.state.paused_during_run then
      return doc
    end
  end
  local function footer(turn)
    turn.sessions = area.sessions
    local reading = ui.document_state(win:key("naive.history"))
    if reading and not reading.follow and reading.rows > reading.height then
      turn.follow = function()
        ui.document_action(win:key("naive.history"), function(ctx)
          ctx.reader:follow(true)
        end)
      end
    end
    local rows, delay = opts.footer(turn)
    if rows and #rows == 1 and opts.footer == require("naive.components.activity") then
      return { turn.follow and "  reading" or "", rows[1] }, delay
    end
    return rows, delay
  end
  return ui.column { doc, ui.text(footer, { context = "turn", height = height }) }
end
