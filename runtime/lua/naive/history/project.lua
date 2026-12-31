local ui = require("naive.ui")
local render = require("naive.history.render")
local stream = require("naive.history.stream")
local diagnostic = render.diagnostic
local formatted = render.formatted
local guided = render.guided
local prepend = render.prepend
local preview = render.preview
local prompt_links = render.prompt_links
local single_line = render.single_line
local markdown = stream.markdown
local previews = stream.previews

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
      local renderer = original and api.default_tool or api.renderers[kind] or api.renderers.tool
      if
        renderer ~= api.default_tool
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

return { render = project, turn_spec = turn_spec }
