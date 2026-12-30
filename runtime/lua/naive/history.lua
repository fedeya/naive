local ui = require("naive.ui")
local projections = setmetatable({}, { __mode = "k" })
local models = setmetatable({}, { __mode = "k" })
local materialize
local function ensure(state, doc, a, b)
  local first, last = math.min(a, b), math.max(a, b)
  for _, page in ipairs(state.pages) do
    local start = math.max(page.first, first)
    local finish = math.min(page.last, last)
    if start <= finish then
      doc:load(page.id, start - page.first, finish - start + 1)
    end
  end
end

local function visible(ctx, turn, last, state)
  local list = turn.owned_rows or turn.rows
  for i = last and #list or 1, last and 1 or #list, last and -1 or 1 do
    local a, b = ctx.document:item_bounds(list[i].id)
    if a then
      return last and b or a
    end
  end
  for i = last and #list or 1, last and 1 or #list, last and -1 or 1 do
    local parent = list[i].parent
    while parent do
      local a, b = ctx.document:item_bounds(parent)
      if a then
        return last and b or a
      end
      local at = state and state.index[parent]
      local row = at and state.rows[at]
      parent = row and row.parent
    end
  end
end

local function seek(state, ctx, index)
  if index < 1 or index > state.total then
    return ctx:no_target()
  end
  ensure(state, ctx.document, index, index)
  local t = state.at[index]
  if t then
    local first = visible(ctx, t, false, state)
    if first then
      if ctx.mode == "n" and (not ctx.cursor or first.item ~= ctx.cursor.item or first.line ~= ctx.cursor.line) then
        naive.locations.mark(naive.locations.current { ctx = ctx })
      end
      state.targets[ctx.key] = index
      ctx.reader:move(first)
      return ctx:handled()
    end
  end
  return ctx:no_target()
end

local function maps(state)
  local function map(mode, key, fn, target, desc)
    naive.keymap.set(mode, key, fn, { buffer = state.buffer, target = target, desc = desc })
  end
  for _, key in ipairs { "i", "a", "I", "A" } do
    map("n", key, naive.sessions.edit)
  end
  map("n", "<CR>", function(ctx)
    if not ctx.cursor then
      return
    end
    if ctx.cursor.item == "status" and state.retry then
      naive.sessions.focus(state.session)
      return ctx:handled()
    end
    local id = ctx.cursor.item
    local current = state.rows[state.index[id]]
    if not ctx.column and current and current.media_actions and current.media_actions[ctx.document:link()] then
      if ctx.reader:open_link() then
        return ctx:handled()
      end
    end
    local turn = state.owner[id]
    local source = turn and turn.sources and turn.sources[id]
    local target = { window = ctx.window and ctx.window.id, session = state.session }
    if source then
      target.turn, target.item, target.key = turn.index, source.item, source.key
    end
    if require("naive.subagents").enter(nil, target) then
      return
    end
    if state.parents[id] then
      ctx.reader:fold(id, not ctx.reader:folded(id))
    end
  end, "item")
  map("n", "gg", function(ctx)
    if ctx.count_given then
      return ctx:no_target()
    end
    return seek(state, ctx, 1)
  end)
  map("n", "G", function(ctx)
    if not ctx.count_given then
      if not ctx.reader:follow() then
        naive.locations.mark(naive.locations.current { ctx = ctx })
      end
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
      local turn = state.owner[ctx.cursor.item]
      if not turn or not turn.index then
        return ctx:no_target()
      end
      local snapshot = setmetatable({ jobs = {}, searching = true }, { __index = state })
      local n = turn.group and (step > 0 and turn.group.first or turn.group.last) or turn.index
      while n >= 1 and n <= state.total do
        local t = state.at[n] or materialize(snapshot, n, false, false)
        local head = t.group and t.group.head or t
        local rows = head.rows
        local start, stop = 1, #rows
        if step < 0 then
          start, stop = stop, start
        end
        for j = start, stop, step do
          local row = rows[j]
          local at = state.index[row.id]
          if row.foldable and (not at or (at - i) * step > 0) then
            local p = ctx.document:item_bounds(row.id)
            if p or not at and not row.parent then
              count = count - 1
              if count == 0 then
                if ctx.mode == "n" then
                  naive.locations.mark(naive.locations.current { ctx = ctx })
                end
                local row_owner = head.owners and head.owners[row.id] or t
                state.targets[ctx.key] = row_owner.index
                if p then
                  return ctx:motion(p, "line", "inclusive")
                end
                ctx.reader:jump(row.id)
                return ctx:handled()
              end
            end
          end
        end
        n = (t.group and (step > 0 and t.group.last or t.group.first) or n) + step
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
      if
        turn
        and turn.index
        and not (turn.group and turn.group.first < turn.group.last)
        and #key > 1
        and ctx.mode == "n"
      then
        return seek(state, ctx, turn.index + step * left)
      end
      while state.rows[i + step] do
        local page = state.rows[i + step]
        if page.deferred then
          local previous = state.rows[i].id
          ctx.document:load(page.id, step > 0 and 0 or page.deferred - 1)
          i = state.index[previous]
        else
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
      end
      if key == "}" and ctx.mode == "n" and left == ctx.count then
        ctx.reader:follow(true)
        return ctx:handled()
      end
      return ctx:no_target()
    end)
  end
  local function object(ctx, spec)
    local all = spec.all
    local turn = ctx.cursor and state.owner[ctx.cursor.item]
    if not turn or not turn.index then
      return ctx:no_target()
    end
    local first, last, covered = nil, nil, {}
    local start = all and 1 or turn.index
    local finish = all and state.total or math.min(state.total, turn.index + ctx.count - 1)
    ensure(state, ctx.document, start, finish)
    for _, t in ipairs(state.order) do
      if t.index >= start and t.index <= finish then
        if t.pending then
          return ctx:no_target()
        end
        covered[#covered + 1] = t
        for _, row in ipairs(t.owned_rows or t.rows) do
          local a, b = ctx.document:item_bounds(row.id)
          if a then
            first, last = first or a, b
          end
        end
      end
    end
    if not first then
      return ctx:no_target()
    end
    local turns = {}
    for n, t in ipairs(covered) do
      local items = {}
      for i, item in ipairs(t.items) do
        local tool = item.kind ~= "message" and item.kind ~= "prompt"
        items[i] = {
          id = item.id,
          kind = item.kind,
          title = item.title,
          data = item.data,
          status = item.status,
          foldable = item.foldable,
          text = (spec.output or not tool) and table.concat(item.chunks) or nil,
        }
      end
      turns[n] = {
        index = t.index,
        run = t.run,
        prompt = t.prompt,
        items = items,
        accepted = t.accepted,
        prompt_item = t.prompt_item,
        status = t.status,
        requests = t.requests,
        duration_ms = t.duration_ms,
        error = t.error,
        notice = t.notice,
        activity = t.activity,
        progress = t.progress,
      }
    end
    local value = spec.read(turns, state.snapshot)
    if type(value) ~= "string" or value == "" then
      return ctx:no_target()
    end
    return ctx:range(first, last, "line", "inclusive", {
      validate = function()
        local offset = state.turns[covered[1].run] and state.turns[covered[1].run].index
        if not offset then
          return false
        end
        for n, t in ipairs(covered) do
          if not state.at[offset + n - 1] or state.at[offset + n - 1].identity ~= t.identity then
            return false
          end
        end
        return true
      end,
      export = function()
        return value
      end,
    })
  end
  require("naive.objects")._attach(state.buffer, function(key, spec)
    local function select(ctx)
      return object(ctx, spec)
    end
    map({ "x", "o" }, key, select, nil, spec.desc)
    if key:sub(1, 1) == "i" then
      map({ "x", "o" }, "a" .. key:sub(2), select, nil, spec.desc)
    end
  end)
end

local function close(state, job)
  if job.stream then
    job.stream:close()
    state.active = state.active - 1
    job.stream = nil
  end
end

local function suspend(state)
  for _, job in pairs(state.jobs) do
    close(state, job)
  end
  if state.timer then
    naive.cancel_timer(state.timer)
    state.timer = nil
  end
  state.suspended = true
end

local function diagnostic(err)
  local ok, reason = pcall(tostring, err)
  local message = ok and reason:match("^[^\r\n]*"):gsub("^.-:%d+: ", "")
  if not message or message == "" or not utf8.len(message) then
    message = "Invalid transcript item"
  end
  return { id = "error", text = "Lua · " .. message, style = "warning" }
end

local function dimension(value)
  return math.type(value) == "integer" and value > 0 and value <= 0xffffffff
end

local function render_override(state, block, ctx, render)
  local end_byte = block.group_end_byte or block.end_byte
  local function source()
    return ctx.text():sub(block.start_byte + 1, end_byte)
  end
  local item = state.draw(render, {
    id = block.id,
    kind = block.kind,
    block = block.block,
    source = source,
    start_byte = block.start_byte,
    end_byte = end_byte,
  }, ctx)
  if item == nil then
    return block
  end
  assert(type(item) == "table", "Expected a Markdown document item")
  local images = item.images or {}
  for _, image in pairs(images) do
    assert(type(image) == "table" and type(image.rgba) == "string", "Expected a thumbnail")
    assert(dimension(image.columns) and dimension(image.rows), "Invalid thumbnail sample dimensions")
    if image.width ~= nil or image.height ~= nil then
      assert(dimension(image.width) and dimension(image.height), "Invalid thumbnail dimensions")
    end
    ui.image_rows(image, 1, 1)
  end
  if item.background then
    assert(type(item.background) == "string" and utf8.len(item.background), "Expected a highlight name")
  end
  if item.extend then
    assert(math.type(item.extend) == "integer" and item.extend >= 0, "Expected a nonnegative margin")
  end
  local actions = {}
  local function prepare(variant)
    assert(not variant.deferred, "Expected a loaded Markdown item")
    variant.id, variant.parent = block.id, block.parent
    variant.gap = variant.gap or block.gap
    local ready = naive.buffers.prepare_item(variant)
    for _, line in ipairs(variant.lines or {}) do
      if line.media and line.media.action then
        actions[line.media.action] = true
      end
    end
    for _, spec in ipairs(variant.media or {}) do
      if spec.action then
        actions[spec.action] = true
      end
    end
    return ready
  end
  local ready = prepare(item)
  if item.by_width then
    ready.by_width = {}
    for width, variant in pairs(item.by_width) do
      assert(math.type(width) == "integer" and width > 0, "Expected a positive width")
      ready.by_width[width] = prepare(variant)
    end
  end
  ready.start_byte, ready.end_byte = block.start_byte, end_byte
  ready.background, ready.extend = item.background, item.extend
  ready.custom, ready.thumbnails, ready.media_actions = true, images, actions
  return ready
end

local function override(state, block, ctx)
  local render = naive.transcript.markdown[block.kind]
  if not render then
    return block
  end
  local ok, result = pcall(render_override, state, block, ctx, render)
  if ok then
    return result
  end
  block.warning = diagnostic(result)
  return block
end

local function apply(rows, patch, state, ctx)
  local removed, updated = {}, {}
  for _, id in ipairs(patch.removed or {}) do
    removed[id] = true
  end
  for _, row in ipairs(patch.updated or {}) do
    updated[row.id] = ctx and override(state, row, ctx) or row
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
    table.insert(rows, op.index, ctx and override(state, op.item, ctx) or op.item)
  end
  return patch.unmatched_media
end

local function previews(body)
  if not body.images or #body.images == 0 then
    return
  end
  local media = { specs = {}, images = {}, actions = {}, entries = body.images }
  for i, entry in ipairs(body.images) do
    local offset = math.type(entry.offset) == "integer" and entry.offset > 0 and entry.offset or nil
    local url = type(entry.url) == "string" and entry.url ~= "" and entry.url or nil
    if offset or url then
      local image = entry.thumbnail
      media.images[i] = image
      if entry.value then
        media.actions[entry.value] = true
      end
      media.specs[#media.specs + 1] = {
        id = i,
        offset = offset,
        url = url,
        action = entry.value,
        width_px = image.width or image.columns,
        height_px = image.height or image.rows,
        max_columns = body.columns or 48,
        max_rows = math.min(body.rows or 12, 12),
      }
    end
  end
  return media
end

local function same_media(a, b)
  if not a or not b then
    return a == b
  end
  if #a ~= #b then
    return false
  end
  for i, spec in ipairs(a) do
    local other = b[i]
    if
      spec.id ~= other.id
      or spec.offset ~= other.offset
      or spec.url ~= other.url
      or spec.action ~= other.action
      or spec.width_px ~= other.width_px
      or spec.height_px ~= other.height_px
      or spec.max_columns ~= other.max_columns
      or spec.max_rows ~= other.max_rows
    then
      return false
    end
  end
  return true
end

local function markdown(state, t, item, key, parent, gap, media, ctx)
  local specs = media and media.specs
  local api = naive.transcript
  local opts = {
    media = specs,
    disable_links = not api.actions,
    defer_layout = true,
    gap = gap,
    prefix = key .. "/md/",
    width = state.width,
    parent = parent,
  }
  local job = state.jobs[key]
  local changed = job and not same_media(job.media, specs)
  if
    not job
    or changed
    or job.chunks ~= item.chunks
    or job.parent ~= parent
    or job.gap ~= gap
    or job.version ~= state.version
    or job.actions ~= api.actions
    or job.override_width ~= (ctx and ctx.columns)
  then
    if job then
      close(state, job)
    end
    job = {
      media = specs,
      override_width = ctx and ctx.columns,
      rows = job and job.parent == parent and job.rows or {},
      previews = job and job.parent == parent and job.previews or nil,
      gap = gap,
      sent = 0,
      chunks = item.chunks,
      parent = parent,
      version = state.version,
      actions = api.actions,
    }
    state.jobs[key] = job
  end
  t.jobs[#t.jobs + 1] = key
  local snapshot = not job.bytes or job.bytes == item.bytes
  local limit = t.active and 8192 or 16384
  if job.stream or job.complete or item.bytes > limit or (not snapshot and item.bytes > 1024) then
    t.sensitive = true
  end
  if
    state.searching
    or not job.stream and not job.complete and (item.bytes <= 1024 or (snapshot and item.bytes <= limit))
  then
    if job.bytes ~= item.bytes or job.gap ~= gap then
      local text = ctx and ctx.text() or table.concat(item.chunks)
      opts.actions = api.actions and state.draw(api.actions, item.kind, text)
      job.rows = {}
      job.unmatched = apply(job.rows, naive.buffers.markdown_blocks(text, opts), state, ctx)
      job.bytes, job.gap = item.bytes, gap
    end
  elseif not job.complete or job.complete ~= state.sizes or job.bytes ~= item.bytes then
    if not job.stream and state.active >= 4 then
      t.pending = true
      return job.rows, job.previews
    end
    if not job.stream then
      job.stream = naive.buffers.markdown(opts)
      state.active = state.active + 1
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
      job.unmatched = apply(job.rows, patch, state, ctx)
    end
    if not done then
      t.pending = true
    elseif item.status ~= "running" or not t.active then
      close(state, job)
      job.complete, job.bytes = state.sizes, item.bytes
    end
  end
  if not job.reset then
    if media then
      media.unmatched = job.unmatched
    end
    job.previews = media
  end
  return job.rows, job.previews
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
      if action then
        span.action, span.underline = action.value, action.underline
      end
      spans[#spans + 1] = span
      at = stop
    end
    while actions[i] and actions[i].first < finish do
      local a = actions[i]
      part(a.first)
      part(math.min(finish, a.last + 1), a)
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

local function single_line(line, clip, marker)
  if type(line) == "string" then
    line = { ui.span(line) }
  end
  local spans = {}
  for i, span in ipairs(line) do
    local value = span.text:gsub("%c", " ")
    if marker and i == 1 and value:sub(1, #marker) == marker then
      value = value:sub(#marker + 1)
    end
    local part = { text = value, style = span.style, bold = span.bold, italic = span.italic }
    spans[i] = part
    if clip then
      part.text = naive.str.truncate(value, clip)
      clip = clip - naive.str.width(part.text)
      if clip <= 0 or part.text ~= value then
        break
      end
    end
  end
  return spans
end

local function prepend(line, first, rest)
  local prefix = line.prefix or {}
  if prefix.text then
    prefix = { prefix }
  end
  local continuation = line.continuation or {}
  if continuation.text then
    continuation = { continuation }
  end
  if #continuation == 0 and #prefix > 0 then
    local width = 0
    for _, span in ipairs(prefix) do
      width = width + naive.str.width(span.display or span.text)
    end
    continuation = { ui.span((" "):rep(width)) }
  end
  table.insert(prefix, 1, first)
  line.prefix = prefix
  table.insert(continuation, 1, rest)
  line.continuation = continuation
end

local function guided(line, style, last)
  prepend(line, ui.span(last and " ╰ " or " │ ", style), ui.span(" │ ", style))
end

local function formatted(key, parent, body, style, guide, format, language, clip, actions)
  local code = format == "diff" or format == "search" or format == "code" or format == "shell"
  local row = { id = key, parent = parent, foldable = false, lines = {}, wrap_words = not code }
  if format == "diff" then
    body = ui.diff(body, nil, { logical = true })
  elseif format == "search" then
    body = naive.syntax.search(body)
  elseif format == "code" then
    assert(language == nil or type(language) == "string", "Expected a language name")
    body = naive.syntax.highlight(body, language or "")
  elseif format == "shell" then
    body = naive.syntax.shell(body)
  elseif format == "markdown" then
    body = ui.markdown(body, nil, { logical = true, actions = actions })
  end
  local content = lines(body, style)
  for n, line in ipairs(content) do
    if type(line) == "string" then
      line = { ui.span(line, style) }
    end
    local source = {
      id = tostring(n),
      spans = line.body and line.body:find("\t", 1, true) and { ui.span(line.body) } or line,
      prefix = line.prefix_spans,
      continuation = line.continuation_span or (line.continuation and ui.span(line.continuation, "muted")),
      fill = line.rule and ui.span("─", "muted"),
      background = line.background or (code and "code" or nil),
      padding = format == "markdown" and line.background ~= nil,
      wrap_words = not code and not line.background,
    }
    if line.gutter and #line.gutter > 0 then
      local number, sign = line.gutter:match("^(%s*%d+ )(.*)$")
      if number then
        prepend(source, ui.span(number, "muted"), ui.span(string.rep(" ", #number)))
      else
        sign = line.gutter
      end
      if sign ~= "" then
        table.insert(source.spans, 1, ui.span(sign, line.background))
      end
    end
    if guide then
      guided(source, guide, n == #content)
    end
    if clip then
      source.spans = single_line(source.spans, math.max(1, clip - (guide and 3 or 0)))
    end
    row.lines[n] = source
  end
  if #row.lines == 0 then
    row.lines[1] = { id = "1", text = "" }
  end
  return row
end

local function preview_tail(item)
  local chunks = item.chunks
  local tail = ""
  for i = #chunks, 1, -1 do
    tail = chunks[i]:sub(-(1024 - #tail)) .. tail
    if #tail == 1024 then
      break
    end
  end
  return tail:gsub("^[\128-\191]+", ""):gsub("%s+$", "")
end

local preview_lines = 16
local patches = setmetatable({}, { __mode = "k" })

local function patch_head(chunks, width)
  local limit = math.max(1024, width * preview_lines * 4)
  local parts, lines = {}, 0
  for i, chunk in ipairs(chunks) do
    local at = 1
    while true do
      local stop = chunk:find("\n", at, true)
      if not stop or stop > limit then
        break
      end
      lines, at = lines + 1, stop + 1
      if lines == preview_lines then
        parts[i] = chunk:sub(1, stop)
        return table.concat(parts)
      end
    end
    if #chunk > limit then
      parts[i] = chunk:sub(1, utf8.offset(chunk, 0, limit + 1) - 1)
      break
    end
    parts[i] = chunk
    limit = limit - #chunk
  end
  return table.concat(parts)
end

local function patch_preview(item, width, sizes)
  local chunks = item.chunks
  local cache = patches[chunks]
  if not cache then
    cache = { count = 0, breaks = 0 }
    patches[chunks] = cache
  end
  if
    cache.revision ~= item.revision
    or cache.sizes ~= sizes
    or cache.status ~= item.status
    or cache.count ~= #chunks
  then
    for i = cache.count + 1, #chunks do
      for _ in chunks[i]:gmatch("\n") do
        cache.breaks = cache.breaks + 1
      end
    end
    cache.count, cache.revision, cache.status, cache.sizes = #chunks, item.revision, item.status, sizes
    cache.rows = {}
  end
  if cache.rows[width] then
    return cache.rows[width]
  end
  local running = item.status == "running"
  local diff = ui.diff(running and patch_head(chunks, width) or preview_tail(item), width)
  local rows = {}
  local first = running and 1 or math.max(1, #diff - 1)
  local last = running and math.min(preview_lines, #diff) or #diff
  for i = first, last do
    local line = diff[i]
    rows[#rows + 1] = {
      id = "preview" .. i,
      spans = line,
      background = line.background or "code",
      wrap_words = false,
    }
  end
  if running and diff[last] then
    local total = cache.breaks + (chunks[#chunks]:sub(-1) == "\n" and 0 or 1)
    local more = total - diff[last].source + (diff[last].last and 0 or 1)
    if more > 0 then
      rows[#rows + 1] =
        { id = "more", text = ("… %d more line%s"):format(more, more == 1 and "" or "s"), style = "muted" }
    end
  end
  cache.rows[width] = rows
  return rows
end

local function preview(header, item, width, format, language, sizes)
  if item.bytes == 0 then
    return
  end
  if format == "diff" then
    local rows = patch_preview(item, width, sizes)
    table.move(rows, 1, #rows, #header.lines + 1, header.lines)
    return
  end
  local tail = preview_tail(item)
  if tail == "" then
    return
  end
  local room = math.max(1, width - 3)
  local thinking = item.kind == "thinking"
  local rows
  if thinking or format == "code" then
    rows = naive.syntax.highlight(tail, language or "", room)
  else
    rows = naive.syntax.shell(tail, room)
  end
  for i = math.max(1, #rows - 1), #rows do
    if thinking then
      for _, span in ipairs(rows[i]) do
        span.style = "muted"
      end
    end
    local line = { id = "preview" .. i, spans = rows[i], wrap_words = false }
    if not thinking then
      line.background = "code"
    end
    guided(line, "muted", i == #rows)
    header.lines[#header.lines + 1] = line
  end
end

local function turn_spec(state, t)
  local prompt = t.prompt_item
  prompt.index = 0
  prompt.chunks, prompt.bytes = { t.prompt }, #t.prompt
  return setmetatable({ prompt = prompt, session = state.session }, { __index = t })
end

local function blocks_for(state, members, render, view)
  local nodes
  if type(render) == "table" then
    assert(type(render.render) == "function", "Expected a transcript group render function")
    local specs = {}
    for i, member in ipairs(members) do
      specs[i] = turn_spec(state, member)
    end
    nodes = state.draw(render.render, specs, view)
  else
    assert(type(render) == "function", "Expected a transcript projection function or table")
    nodes = state.draw(render, turn_spec(state, members[1]), view)
  end
  assert(type(nodes) == "table" and not nodes.kind, "Expected an array of transcript blocks")
  return nodes
end

local function copy_turn(t)
  local copy = {}
  for k, v in pairs(t) do
    copy[k] = v
  end
  return copy
end

local function project(state, members, original, prefix)
  local api = naive.transcript
  local head = members[1]
  local width = state.columns
  local view = { width = width + 2 * state.margin, window = state.window, session = state.session }
  prefix = prefix or head.run .. "/"
  local gap, after = 0, head.index > 1 and 1 or 0
  local current_turn, current, anchor, base
  local owner_of = {}
  for _, member in ipairs(members) do
    member.sources, member.owned_rows = {}, {}
    owner_of[member.prompt_item] = member
    for _, item in ipairs(member.items) do
      owner_of[item] = member
    end
  end
  head.owners = {}
  local ids = {}
  local function add(row)
    assert(not ids[row.id], "Duplicate transcript item " .. row.id)
    assert(not row.parent or ids[row.parent], "Expected a preceding transcript parent")
    ids[row.id] = true
    if not row.block then
      row.gap = gap
    end
    gap = 0
    local row_owner = current_turn or head
    head.rows[#head.rows + 1] = row
    head.owners[row.id] = row_owner
    row_owner.owned_rows[#row_owner.owned_rows + 1] = row
    if current then
      row_owner.sources[row.id] = { item = current, key = anchor, base = base }
      if row.end_byte then
        base = row.end_byte
      end
    end
  end
  local function text(key, parent, body, style, guide)
    local row = formatted(key, parent, body, style, guide)
    if #row.lines > 0 then
      add(row)
    end
    return row
  end
  local function variants(row, render)
    local sensitive = head.sensitive or (current_turn and current_turn.sensitive)
    if sensitive and state.width > width then
      row.by_width = {}
      for _, columns in ipairs(state.wider) do
        row.by_width[columns] = naive.buffers.prepare_item(render(columns))
      end
    end
    add(row)
  end
  local headings = {}
  local function collect(nodes, path, result)
    for _, node in ipairs(nodes) do
      if node.kind == "fold" then
        local key = path .. "fold/" .. node.key
        result[key] = node.summary
        collect(node.children, key .. "/", result)
      end
    end
  end
  local function fold(key, parent, node)
    local function heading(columns)
      local context = { width = columns + 2 * state.margin, window = view.window, session = view.session }
      local summary = node.summary
      if columns ~= width then
        if not headings[columns] then
          headings[columns] = {}
          collect(blocks_for(state, members, state.render, context), prefix, headings[columns])
        end
        summary = headings[columns][key] or summary
      end
      local row = formatted(key, parent, { single_line(summary, math.max(1, columns - 2)) })
      row.foldable, row.folded, row.gap = true, true, gap
      row.gutter =
        { open = ui.span("▾ ", "muted"), closed = ui.span("▸ ", "muted"), leaf = ui.span("▸ ", "muted") }
      return row
    end
    variants(heading(width), heading)
  end
  local function media(key, parent, entry, body, guide, top, column)
    local image = entry.thumbnail
    local spec = {
      id = 1,
      width_px = image.width or image.columns,
      height_px = image.height or image.rows,
      column = column or (guide and 3 or 0),
      max_columns = body.columns or 48,
      max_rows = body.rows or 10,
      alt = entry.alt or "[image]",
      action = entry.value,
    }
    local line = { id = "image", media = spec }
    if guide then
      guided(line, "muted", false)
    end
    local actions = entry.value and { [entry.value] = true } or nil
    add {
      id = key,
      parent = parent,
      foldable = false,
      gap = top,
      lines = { line },
      thumbnails = { image },
      media_actions = actions,
    }
  end
  local visit
  local function source(item, parent, composed)
    local item_turn = owner_of[item]
    assert(item_turn, "Invalid transcript item")
    local kind = item.kind
    current_turn, current, base = item_turn, item.index, 0
    local key = item_turn.run .. "/item/" .. #item.id .. ":" .. item.id
    local content
    local function read()
      content = content or table.concat(item.chunks)
      return content
    end
    local v = {
      width = view.width,
      columns = state.columns,
      window = view.window,
      session = view.session,
      text = read,
      expanded = false,
      live_preview = item_turn.active and item_turn.items[#item_turn.items] == item or false,
    }
    if not original and not composed and api.items[kind] then
      local blocks = state.draw(api.items[kind], item, v)
      if blocks then
        item_turn.sensitive, head.sensitive = true, true
        gap = after
        return visit(blocks, parent, key .. "/", true)
      end
    end
    local style = api.blocks[kind] or {}
    gap = math.max(after, style.before or 0)
    if #head.rows == 0 and head.index == 1 then
      gap = 0
    end
    after = style.after or 0
    if kind == "prompt" then
      local pad = string.rep(" ", math.max(0, (style.margin or 0) + (style.padding or 0) - state.margin))
      local marker = style.prefix or ui.span("")
      local raw = read()
      local actions = api.actions
        and api.actions ~= require("naive.links")._shared
        and state.draw(api.actions, kind, raw)
      local format = api.formats.prompt
      local row = formatted(key, parent, raw, "text", nil, format, nil, nil, actions or nil)
      if actions and (not format or format == "text") then
        prompt_links(row, actions)
      end
      local indent = ui.span(pad .. string.rep(" ", naive.str.width(marker.text)))
      for n, line in ipairs(row.lines) do
        prepend(line, n == 1 and ui.span(pad .. marker.text, marker.style, marker.bold) or indent, indent)
      end
      add(row)
      row.background = style.background
      row.padding_top, row.padding_bottom = style.top, style.bottom
      row.extend = math.max(0, state.margin - (style.margin or 0))
      if item.status == "failed" or item.status == "declined" or item.status == "interrupted" then
        row.padding_bottom = math.max(0, (style.bottom or 0) - 1)
        local label = item.status == "interrupted" and "Not confirmed" or "Send failed"
        local status = text(key .. "/status", parent, label, "muted")
        prepend(status.lines[1], indent, indent)
        status.background, status.extend = row.background, row.extend
      end
      return
    end
    local body
    if kind ~= "message" then
      local renderer = original and api._tool or api.renderers[kind] or api.renderers.tool
      if
        renderer ~= api._tool
        or item.status ~= "completed"
        or type(item.data) == "table"
          and (item.data.duration_ms or item.data.command or item.data.thumbnail or item.data.exit_code)
      then
        item_turn.sensitive, head.sensitive = true, true
      end
      item_turn.minwidth = math.max(item_turn.minwidth, naive.str.width(item.title) + 10)
      head.minwidth = math.max(head.minwidth, item_turn.minwidth)
      if state.columns < item_turn.minwidth then
        item_turn.sensitive, head.sensitive = true, true
      end
      local closed = not (
        item_turn.status == "working"
        and item_turn.items[#item_turn.items] == item
        and type(item.data) == "table"
        and item.data.thumbnail
      )
      for _, r in ipairs(item_turn.requests or {}) do
        if kind == "edit" and r.kind == "approval" and (not r.data or not r.data.item or r.data.item == item.id) then
          closed = false
        end
      end
      local function render_header(columns)
        local context = setmetatable({
          columns = columns,
          width = columns + 2 * state.margin,
          expanded = false,
          live_preview = v.live_preview,
        }, { __index = v })
        local rendered = state.draw(renderer, item, context)
        local marker = item.foldable and "▸ " or "· "
        local first = type(rendered.summary) == "table" and rendered.summary[1]
        local tone = first and first.text:sub(1, #marker) == marker and first.style or "muted"
        local summary = single_line(rendered.summary, math.max(1, columns - 2), marker)
        local header = formatted(key, parent, { summary })
        header.gutter = { open = ui.span("▾ ", tone), closed = ui.span("▸ ", tone), leaf = ui.span("· ", tone) }
        header.foldable, header.folded, header.gap = item.foldable, closed, gap
        if not item.foldable then
          return header
        end
        if not original and (item.status == "running" or item.status == "failed" or item.status == "interrupted") then
          local live = rendered.body or (api.bodies[kind] and state.draw(api.bodies[kind], item, context))
          local spec = type(live) == "table" and live or { format = live }
          preview(header, item, columns, spec.format or api.formats[kind], spec.language, state.sizes)
        end
        context.expanded, context.live_preview = true, false
        local expanded = state.draw(renderer, item, context)
        header.expanded = single_line(expanded.summary, math.max(1, columns - 2), "▾ ")
        return header, expanded.body or rendered.body
      end
      local header
      header, body = render_header(width)
      variants(header, render_header)
      if not item.foldable then
        return
      end
      parent = key
      v.expanded, v.live_preview = true, false
      key = key .. "/body"
    end
    body = body or (api.bodies[kind] and state.draw(api.bodies[kind], item, v)) or {}
    if type(body) == "string" then
      body = { format = body }
    end
    local format = body.format or api.formats[kind]
    if format == "image" then
      media(key .. "/image", parent, body, body, true)
      if item.bytes == 0 then
        return
      end
    end
    local empty = item.bytes == 0 or (item.foldable and item.bytes <= 2 and read():match("^\r?\n$"))
    local entries, unmatched = body.images
    if not empty then
      if format == "markdown" then
        local ctx = not original and next(api.markdown) and v or nil
        if ctx then
          item_turn.sensitive, head.sensitive = true, true
        end
        local rows, pictures = markdown(state, item_turn, item, key, parent, gap, previews(body), ctx)
        if item_turn.pending then
          head.pending = true
        end
        entries, unmatched = pictures and pictures.entries, pictures and pictures.unmatched
        local md = require("naive.markdown")
        local images_mod = require("naive.images")
        local function fence(row, settled, first)
          local block = not row.custom and row.code_block
          if not block or not settled or not md.blocks[block.language] then
            return false
          end
          local rendered = md.resolve(block.language, block.text)
          if not rendered then
            return false
          end
          local top = first and gap or 1
          local indent = block.indent or 0
          local pad = indent > 0 and string.rep(" ", indent) or ""
          if rendered.image then
            media(row.id .. "/rendered", parent, {
              thumbnail = rendered.image,
              value = images_mod.action(rendered.image),
              alt = rendered.alt or block.language,
            }, { columns = 88, rows = 22 }, false, top, indent)
          elseif rendered.lines then
            local content = rendered.lines
            if indent > 0 then
              content = {}
              for n, rline in ipairs(rendered.lines) do
                local copy = { ui.span(pad) }
                for k, part in ipairs(rline) do
                  copy[k + 1] = part
                end
                copy.background = rline.background
                content[n] = copy
              end
            end
            local styled = formatted(row.id .. "/rendered", parent, content)
            styled.gap = top
            add(styled)
          else
            return false
          end
          local fold_id = row.id .. "/source"
          local header = formatted(fold_id, parent, { { ui.span(block.language, "muted") } })
          header.foldable, header.folded, header.gap = true, true, 0
          header.gutter = {
            open = ui.span(pad .. "▾ ", "muted"),
            closed = ui.span(pad .. "▸ ", "muted"),
            leaf = ui.span(pad .. "▸ ", "muted"),
          }
          add(header)
          local raw = formatted(row.id .. "/raw", fold_id, block.text, nil, "muted", "code", block.language)
          if indent > 0 then
            local lead = ui.span(pad)
            for _, rline in ipairs(raw.lines) do
              prepend(rline, lead, lead)
            end
          end
          raw.gap, raw.end_byte = 0, row.end_byte
          add(raw)
          return true
        end
        local suppressed = {}
        for index, row in ipairs(rows) do
          if not (row.group and suppressed[row.group]) then
            if row.custom then
              suppressed[row.id] = true
            end
            if row.warning then
              add { id = row.id .. "/warning", parent = parent, lines = { row.warning } }
            end
            if not fence(row, item.status ~= "running" or index < #rows, index == 1) then
              if pictures and not row.custom then
                row.thumbnails, row.media_actions = pictures.images, pictures.actions
              end
              add(row)
            end
          end
        end
      else
        local guide = parent and format ~= "diff" and "muted" or nil
        local function resolve()
          local output = read()
          if item.foldable then
            output = output:gsub("\r?\n$", "")
          end
          return formatted(key, parent, output, nil, guide, format, body.language)
        end
        if parent then
          local prior = state.rows[state.index[key]]
          if
            prior
            and prior.chunks == item.chunks
            and prior.bytes == item.bytes
            and prior.format == format
            and prior.language == body.language
            and prior.version == state.version
            and prior.parent == parent
          then
            add(prior)
          else
            add {
              id = key,
              parent = parent,
              resolve = function()
                local ok, result = pcall(function()
                  return naive.buffers.prepare_item(resolve())
                end)
                if ok then
                  return result
                end
                return { id = key, parent = parent, lines = { diagnostic(result) } }
              end,
              chunks = item.chunks,
              bytes = item.bytes,
              format = format,
              language = body.language,
              version = state.version,
            }
          end
        else
          add(resolve())
        end
      end
    elseif item.foldable and not (body.images and body.images[1]) then
      text(key, parent, "No output", "muted", "muted")
    end
    if entries then
      for i, entry in ipairs(entries) do
        if
          format ~= "markdown"
          or empty
          or (entry.url == nil and entry.offset == nil)
          or (unmatched and unmatched[i])
        then
          media(key .. "/image/" .. i, parent, entry, body)
        end
      end
    end
  end
  function visit(nodes, parent, path, composed, start)
    for i = start or 1, #nodes do
      local node = nodes[i]
      if not composed then
        current_turn, current = nil, nil
      end
      anchor = node.key
      if node.kind ~= "item" then
        assert(type(anchor) == "string" and anchor ~= "", "Expected a nonempty block key")
      end
      if node.kind == "item" then
        source(node.source, parent, composed)
      elseif node.kind == "fold" then
        local key = path .. "fold/" .. node.key
        gap, after = after, 0
        fold(key, parent, node)
        local outer_after = after
        gap, after = 0, 0
        visit(node.children, key, key .. "/", composed)
        gap, after = 0, outer_after
      elseif node.kind == "text" then
        local clip = type(node.text) == "table" and width
        if clip then
          assert(#node.text > 0, "Expected one or more transcript text lines")
        end
        local guide = node.guide
        gap, after = after, 0
        add(formatted(path .. "text/" .. node.key, parent, node.text, nil, guide, node.format, node.language, clip))
      else
        error("Invalid transcript block")
      end
    end
  end
  if original or state.render == api.views.full then
    visit(blocks_for(state, members, api.views.full, view), nil, prefix)
  else
    visit(blocks_for(state, members, state.render, view), nil, prefix)
  end
  for _, member in ipairs(members) do
    current_turn, current = member, nil
    if member.notice then
      gap, after = after, 0
      text(member.run .. "/notice", nil, member.notice, "warning")
    end
    if member.error then
      gap = after
      text(member.run .. "/error", nil, member.error, "removed")
    end
  end
  for i, row in ipairs(head.rows) do
    if not row.block and not row.resolve then
      local ready = naive.buffers.prepare_item(row)
      if row.background then
        assert(type(row.background) == "string" and utf8.len(row.background), "Expected a highlight name")
      end
      ready.foldable, ready.background, ready.extend = row.foldable, row.background, row.extend
      ready.thumbnails, ready.media_actions = row.thumbnails, row.media_actions
      local row_owner = head.owners[row.id]
      head.rows[i] = ready
      if row_owner then
        for j = #row_owner.owned_rows, 1, -1 do
          if row_owner.owned_rows[j] == row then
            row_owner.owned_rows[j] = ready
            break
          end
        end
      end
    end
  end
end

local function publish(state, order, changes)
  if changes and state.page_total == state.total and state.order and #order == #state.order then
    local updated, stable = {}, true
    for _, t in ipairs(changes) do
      local old = state.at[t.index]
      if not old or old.run ~= t.run or #old.rows ~= #t.rows then
        stable = false
        break
      end
      for n, row in ipairs(t.rows) do
        local i = state.index[row.id]
        local row_owner = t.owners and t.owners[row.id] or t
        if
          not i
          or old.rows[n].id ~= row.id
          or state.rows[i].parent ~= row.parent
          or not state.owner[row.id]
          or state.owner[row.id].run ~= row_owner.run
        then
          stable = false
          break
        end
        if state.rows[i] ~= row then
          updated[#updated + 1] = row
        end
      end
    end
    if stable then
      if #updated > 0 then
        assert(state.buffer:patch(state.buffer.revision, { updated = updated }))
      end
      for _, t in ipairs(changes) do
        for _, row in ipairs(t.rows) do
          state.rows[state.index[row.id]], state.owner[row.id] = row, t.owners and t.owners[row.id] or t
        end
      end
      state.order = order
      return
    end
  end
  local rows, index, owner, parents = {}, {}, {}, {}
  local updated, removed, inserted, moved = {}, {}, {}, {}
  local pages, next_index = {}, 1
  local function defer(last)
    if next_index > last then
      return
    end
    local id = ("pages/%d/%d"):format(next_index, last)
    local page = state.rows[state.index[id]]
      or { id = id, first = next_index, last = last, deferred = last - next_index + 1 }
    pages[#pages + 1] = page
    rows[#rows + 1] = page
    index[id] = #rows
    if not state.index[id] then
      inserted[#inserted + 1] = { index = #rows, item = page }
    end
  end
  for _, t in ipairs(order) do
    if t.index then
      defer(t.index - 1)
      next_index = t.index + 1
    end
    for _, row in ipairs(t.rows) do
      local id = row.id
      rows[#rows + 1] = row
      index[id], owner[id] = #rows, t.owners and t.owners[id] or t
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
  defer(state.total)
  state.pages, state.page_total = pages, state.total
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

local function read_turn(state, index, changed, resized)
  local api = naive.transcript
  local entry = naive.sessions.turns(state.session, {
    output = true,
    offsets = state.offsets,
    last = 1,
    through = index,
  })[1]
  local dirty = type(entry) == "table"
  local run = dirty and entry.run or entry
  local old = state.turns[run]
  local t = dirty and entry or old
  local sizes = old and old.offsets
  if dirty then
    local cache = { prompt = t.prompt, count = #t.items, active = t.active, revision = t.revision }
    sizes = { t.structure, cache }
    for n, item in ipairs(t.items) do
      item.index = n
      local before = old and old.items[n]
      local size = item.offset + #item.text
      local chunks = item.offset > 0 and before.chunks or {}
      local count = item.offset > 0 and before.count or 0
      if #item.text > 0 then
        count = count + 1
        chunks[count] = item.text
      end
      item.count = count
      item.bytes, item.chunks, item.text = size, chunks, nil
      sizes[item.id] = size
      cache[2 * n - 1], cache[2 * n] = item.revision, item.id
    end
    t.offsets = sizes
  end
  local reflow = not dirty and resized and (t.sensitive or state.columns < (t.minwidth or 0))
  if dirty or t.pending or changed or reflow or old.index ~= index then
    if not dirty then
      t = copy_turn(old)
    end
    t.index = index
    t.identity = not dirty and old.identity or {}
  end
  return t
end

local function fallback_turn(state, t, warning)
  t.rows, t.jobs, t.pending, t.minwidth, t.owners, t.group = warning and { warning } or {}, {}, nil, 0, nil, nil
  t.sensitive = t.prompt_item.data ~= nil
  if not pcall(project, state, { t }, true) then
    t.rows, t.jobs, t.pending, t.sources, t.owned_rows, t.owners = warning and { warning } or {}, {}, nil, {}, {}, nil
    local function fallback(id, body)
      local row = { id = t.run .. "/raw/" .. id, lines = {} }
      for i, line in ipairs(lines(body)) do
        row.lines[i] = { id = tostring(i), spans = line }
      end
      t.rows[#t.rows + 1] = row
      t.owned_rows[#t.owned_rows + 1] = row
    end
    fallback("prompt", "› " .. t.prompt)
    for i, item in ipairs(t.items) do
      if item.kind ~= "message" then
        fallback(i .. "/title", item.title)
      end
      fallback(i, table.concat(item.chunks))
    end
  end
  t.height = 0
  for _, row in ipairs(t.rows) do
    if not row.parent then
      t.height = t.height + (row.line_count or 1)
    end
  end
end

local function render_group(state, members, group_key, group_prefix, join_error)
  local dirty = join_error ~= nil
  for _, member in ipairs(members) do
    local old = state.turns[member.run]
    if old ~= member or not member.group or member.group.key ~= group_key or member.group.prefix ~= group_prefix then
      dirty = true
      break
    end
  end
  if not dirty then
    return members
  end
  local fresh = {}
  local sensitive = state.render ~= naive.transcript.views.full
  for i, member in ipairs(members) do
    local old = state.turns[member.run]
    local t = old == member and copy_turn(old) or member
    t.rows, t.jobs, t.pending, t.minwidth, t.owners, t.owned_rows, t.sources = {}, {}, nil, 0, nil, {}, {}
    t.sensitive = sensitive or t.prompt_item.data ~= nil
    t.height = 0
    fresh[i] = t
  end
  local head = fresh[1]
  local group = { first = head.index, last = fresh[#fresh].index, head = head, prefix = group_prefix, key = group_key }
  for _, member in ipairs(fresh) do
    member.group = group
  end
  local ok, err
  if join_error then
    ok, err = false, join_error
  else
    ok, err = pcall(project, state, fresh, false, group_prefix)
  end
  if not ok then
    local warning = { id = head.run .. "/warning", lines = { diagnostic(err) } }
    for i, member in ipairs(fresh) do
      fallback_turn(state, member, i == 1 and warning or nil)
    end
    return fresh
  end
  for _, row in ipairs(head.rows) do
    if not row.parent then
      head.height = head.height + (row.line_count or 1)
    end
  end
  return fresh
end

function materialize(state, index, changed, resized, accept, cache)
  if not accept and state.scanned and state.scanned[index] then
    return state.scanned[index]
  end
  local function read(n)
    if cache and cache[n] then
      return cache[n]
    end
    local t = read_turn(state, n, changed, resized)
    if cache then
      cache[n] = t
    end
    return t
  end
  local t = read(index)
  if type(state.render) ~= "table" then
    local rendered = render_group(state, { t }, tostring(t.run), t.run .. "/")[1]
    if accept then
      accept(rendered)
    end
    return rendered
  end
  local join = state.render.join
  if type(join) ~= "function" then
    local rendered = render_group(state, { t }, tostring(t.run), t.run .. "/", "Expected a transcript join function")[1]
    if accept then
      accept(rendered)
    end
    return rendered
  end
  local order = { [index] = t }
  local first, last, join_error = index, index, nil
  for _, step in ipairs { -1, 1 } do
    for n = index + step, step < 0 and 1 or state.total, step do
      local neighbor = read(n)
      local prev = step < 0 and neighbor or order[n - 1]
      local next_t = step < 0 and order[n + 1] or neighbor
      local ok, joined = pcall(state.draw, join, turn_spec(state, prev), turn_spec(state, next_t))
      if not ok then
        join_error = joined
        break
      end
      if not joined then
        break
      end
      order[n] = neighbor
      if step < 0 then
        first = n
      else
        last = n
      end
    end
    if join_error then
      break
    end
  end
  local members, runs, prefix = {}, {}, nil
  for n = first, last do
    local member = order[n]
    members[#members + 1] = member
    runs[#runs + 1] = member.run
    local old = state.turns[member.run]
    if not prefix and old and old.group and old.group.prefix == member.run .. "/" then
      prefix = old.group.prefix
    end
  end
  prefix = prefix or members[1].run .. "/"
  local group_key = table.concat(runs, ",")
  local rendered = render_group(state, members, group_key, prefix, join_error)
  local scanned = {}
  for i, member in ipairs(rendered) do
    local n = first + i - 1
    scanned[n] = member
    if accept then
      accept(member)
    end
  end
  if not accept then
    state.scanned = scanned
  end
  return scanned[index]
end

local function load(state, id, backward, count, offset)
  local page = state.rows[state.index[id]]
  assert(page and page.deferred, "stale page")
  local first = backward and page.last - count + 1 or page.first + (offset or 0)
  assert(first >= page.first and count > 0 and first + count - 1 <= page.last, "invalid page range")
  local snapshot = setmetatable({ searching = true }, { __index = state })
  local order = { table.unpack(state.order) }
  local cache = {}
  local function accept(t)
    state.at[t.index], state.turns[t.run], state.offsets[t.run] = t, t, t.offsets
    order[#order + 1] = t
  end
  for index = first, first + count - 1 do
    if not state.at[index] then
      materialize(snapshot, index, false, false, accept, cache)
    end
  end
  table.sort(order, function(a, b)
    return a.index < b.index
  end)
  publish(state, order)
  state.expanded = true
end

local function pages(state, key, from, backward, selection)
  if #state.order == state.total then
    return
  end
  local turn = state.owner[from.item]
  if not turn or not turn.index then
    return
  end
  local start, step = turn.index, backward and -1 or 1
  local offset = 0
  local snapshot = setmetatable({ jobs = {}, searching = true }, { __index = state })
  return function()
    if offset > state.total then
      return
    end
    local n = start + step * offset
    offset = offset + 1
    local index = (n - 1) % state.total + 1
    local t = state.at[index] or materialize(snapshot, index, false, false)
    local rows = t.rows
    local first, last = index, index
    if t.group then
      first, last = t.group.first, t.group.last
      rows = t.group.head.rows
      offset = offset + (backward and index - first or last - index)
    end
    return rows,
      n < 1 or n > state.total,
      function(doc)
        ensure(state, doc, selection and math.min(start, first) or first, selection and math.max(start, last) or last)
        state.targets[key] = index
      end
  end
end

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
  local state = models[buffer]
  if not state then
    state = {
      buffer = buffer,
      render = render,
      window = win.id,
      session = area.session.id,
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
      load(state, ...)
    end,
    search_pages = function(from, backward, selection)
      return pages(state, key, from, backward, selection)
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
