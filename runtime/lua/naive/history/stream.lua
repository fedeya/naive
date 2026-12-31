local ui = require("naive.ui")
local diagnostic = require("naive.history.render").diagnostic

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

return { close = close, suspend = suspend, markdown = markdown, previews = previews }
