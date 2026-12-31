local ui = require("naive.ui")
local word = require("naive.diff.word")

local M = {}
local span = ui.span

function M.display(text, sub)
  if not text:find("[%z\1-\8\10-\31\127\194]") then
    return text
  end
  sub = sub or ""
  return (text:gsub("[%z\1-\8\10-\31\127]", sub):gsub("\194[\128-\159]", sub))
end

function M.spans_width(spans)
  local total = 0
  for _, part in ipairs(spans) do
    total = total + naive.str.width(part.text or "")
  end
  return total
end

function M.align_row(left, right, total_width)
  local line = { table.unpack(left) }
  if not right or #right == 0 then
    return line
  end
  local gap = (total_width and total_width > 0)
      and math.max(2, total_width - M.spans_width(left) - M.spans_width(right))
    or 2
  line[#line + 1] = span(string.rep(" ", gap))
  for _, part in ipairs(right) do
    line[#line + 1] = part
  end
  return line
end

function M.sanitize_spans(src, sub)
  local parts
  for j, part in ipairs(src) do
    local safe = M.display(part.text or "", sub)
    if safe ~= part.text then
      if not parts then
        parts = { table.unpack(src) }
      end
      parts[j] = {
        text = safe,
        style = part.style,
        background = part.background,
        bold = part.bold,
        italic = part.italic,
      }
    end
  end
  return parts or src
end

function M.fit_cell_spans(spans, target_width, fill_bg)
  local out, used = {}, 0
  for _, part in ipairs(spans) do
    if used >= target_width then
      break
    end
    local text = M.display(part.text or "")
    local w = naive.str.width(text)
    if used + w > target_width then
      text = naive.str.truncate(text, target_width - used)
      w = naive.str.width(text)
      out[#out + 1] = {
        text = text,
        style = part.style,
        background = part.background or fill_bg,
        bold = part.bold,
        italic = part.italic,
      }
      used = used + w
      break
    end
    out[#out + 1] = {
      text = text,
      style = part.style,
      background = part.background or fill_bg,
      bold = part.bold,
      italic = part.italic,
    }
    used = used + w
  end
  if used < target_width then
    out[#out + 1] = { text = string.rep(" ", target_width - used), background = fill_bg }
  end
  return out
end

---Parse a unified diff string while preserving raw CRLF lines.
---@param patch string
---@return Naive.DiffLine[]
function M.parse_lines(patch)
  local lines = naive.diff.parse(patch)
  if patch:find("\r", 1, true) then
    local start = 1
    for _, line in ipairs(lines) do
      local stop = patch:find("\n", start, true) or #patch + 1
      line.raw = patch:sub(start, stop - 1)
      start = stop + 1
    end
  end
  return lines
end

---Check whether a cached highlighted hunk matches the current lines.
function M.reusable(hunk, old)
  if not old or not old.highlighted or #old.lines ~= #hunk.lines then
    return false
  end
  for i, line in ipairs(hunk.lines) do
    local c = old.lines[i]
    if c.text ~= line.text or c.kind ~= line.kind or c.new_line ~= line.new_line or c.old_line ~= line.old_line then
      return false
    end
  end
  return true
end

---Highlight a hunk once and cache syntax spans alongside token-level word-diff ranges.
function M.highlight(path, hunk)
  if not hunk.highlighted or hunk.renderer ~= ui.diff then
    hunk.highlighted = ui.diff(hunk.lines, nil, { path = path, logical = true })
    hunk.word_ranges = word.hunk_ranges(hunk.lines)
    hunk.renderer = ui.diff
  end
  return hunk.highlighted, hunk.word_ranges or {}
end

function M.max_digits(hunks)
  local max_n = 1
  for _, hunk in ipairs(hunks or {}) do
    max_n = math.max(max_n, hunk.last_new or 0, hunk.last_old or 0)
    if not hunk.last_new and not hunk.last_old then
      for _, line in ipairs(hunk.lines or {}) do
        max_n = math.max(max_n, line.new_line or 0, line.old_line or 0)
      end
    end
  end
  return math.max(2, #tostring(max_n))
end

local generated_names = {
  ["Cargo.lock"] = true,
  ["package-lock.json"] = true,
  ["pnpm-lock.yaml"] = true,
  ["yarn.lock"] = true,
  ["bun.lock"] = true,
  ["bun.lockb"] = true,
  ["go.sum"] = true,
  ["poetry.lock"] = true,
  ["uv.lock"] = true,
  ["Gemfile.lock"] = true,
  ["composer.lock"] = true,
  ["flake.lock"] = true,
}

---Return whether a path looks like a generated lockfile, bundle or snapshot.
---@param path string
---@return boolean
function M.is_generated(path)
  local name = path:match("([^/]+)$") or path
  return generated_names[name] == true
    or name:match("%.min%.js$") ~= nil
    or name:match("%.min%.css$") ~= nil
    or name:match("%.snap$") ~= nil
end

function M.status_badge(status)
  if status == "added" then
    return "A", "success"
  elseif status == "deleted" or status == "removed" then
    return "D", "removed"
  elseif status == "renamed" then
    return "R", "special"
  end
  return "M", "info"
end

function M.hunk_header(hunk, opts)
  opts = opts or {}
  local raw = hunk.header or (hunk.lines and hunk.lines[1] and hunk.lines[1].text) or ""
  local parsed_scope = raw:match("^@@ [^@]+ @@%s*(.*)$") or ""
  local old_s, old_c, new_s, new_c = raw:match("^@@ %-(%d+),?(%d*) %+(%d+),?(%d*)")
  local p_first = tonumber(new_s) or tonumber(old_s)
  local p_count = tonumber(new_c) or (new_c == "" and 1) or tonumber(old_c) or 1
  local scope = (hunk.scope and hunk.scope ~= "") and hunk.scope or parsed_scope
  local first = hunk.first_new or hunk.first_old or p_first
  local last = hunk.last_new or hunk.last_old or (p_first and p_count > 0 and (p_first + p_count - 1) or p_first)
  local range = first and ((last and last ~= first) and ("L" .. first .. "–" .. last) or ("L" .. first)) or ""

  local avail = opts.width and math.max(16, opts.width - 4) or nil
  local right = range ~= "" and { span(range .. " ", "muted") } or {}
  local left = { span("⋯  ", "muted") }
  if hunk.hidden_before and hunk.hidden_before > 0 then
    local noun = hunk.hidden_before == 1 and "line" or "lines"
    left[#left + 1] = span(("%d %s hidden"):format(hunk.hidden_before, noun), "muted")
    if scope ~= "" then
      left[#left + 1] = span("  ·  ", "muted")
    end
  end
  if scope ~= "" then
    local text = M.display(scope)
    if avail then
      text = naive.str.truncate(text, math.max(8, avail - M.spans_width(left) - M.spans_width(right) - 2))
    end
    local s = span(text, "muted")
    s.italic = true
    left[#left + 1] = s
  elseif opts.fallback_raw and raw ~= "" then
    left[#left + 1] = span(M.display(raw), "muted")
  elseif not hunk.hidden_before then
    left[#left + 1] = span("hunk " .. (hunk.hunk_index or 1), "muted")
  end
  local line = M.align_row(left, right, avail)
  line.kind, line.background, line.gutter = "hunk", "diff.hunk", ""
  return line
end

function M.styled_code_spans(line, ranges, kind, row_bg)
  local parts = { table.unpack(line) }
  local raw = {}
  for i, part in ipairs(parts) do
    raw[i] = part.text or ""
  end
  if table.concat(raw) ~= (line.body or "") then
    parts = { span(line.body or "") }
  end
  if row_bg then
    for i, part in ipairs(parts) do
      parts[i] = {
        text = part.text,
        style = part.style,
        background = part.background or row_bg,
        bold = part.bold,
        italic = part.italic,
      }
    end
  end
  if ranges and #ranges > 0 and (kind == "added" or kind == "removed") then
    parts = word.apply(parts, ranges, kind == "added" and "diff.added.word" or "diff.removed.word")
  end
  return parts
end

function M.unified_line(line, ranges, opts)
  local kind, digits, lead = line.kind, opts.digits or 2, opts.lead or " "
  local empty, fmt = string.rep(" ", digits), "%" .. digits .. "d"
  local num_part
  if opts.dual_numbers then
    num_part = lead
      .. (line.old_line and fmt:format(line.old_line) or empty)
      .. " "
      .. (line.new_line and fmt:format(line.new_line) or empty)
      .. " "
  else
    local n = line.new_line or line.old_line
    num_part = lead .. (n and fmt:format(n) or empty) .. " "
  end
  local bar = kind == "added" and "success" or (kind == "removed" and "removed" or "border")
  local code = M.styled_code_spans(line, ranges and ranges[line.source], kind)
  code.kind, code.body, code.source, code.part, code.last = kind, line.body, line.source, line.part, line.last
  code.old_line, code.new_line, code.background, code.gutter =
    line.old_line, line.new_line, line.background, line.gutter
  code.prefix_spans = { span(num_part, "muted"), span("▎ ", bar) }
  code.continuation_span = { span(string.rep(" ", naive.str.width(num_part)), "muted"), span("▎ ", bar) }
  code.gutter_width = naive.str.width(num_part) + 2
  return code
end

function M.build_split_pairs(lines, start_index)
  local out, i, n = {}, start_index or 2, #lines
  while i <= n do
    local line = lines[i]
    if line.kind == "removed" then
      local rem, add = {}, {}
      while i <= n and lines[i].kind == "removed" do
        rem[#rem + 1], i = { line = lines[i], index = i }, i + 1
      end
      while i <= n and lines[i].kind == "added" do
        add[#add + 1], i = { line = lines[i], index = i }, i + 1
      end
      for k = 1, math.max(#rem, #add) do
        out[#out + 1] = { left = rem[k], right = add[k] }
      end
    elseif line.kind == "added" then
      out[#out + 1], i = { right = { line = line, index = i } }, i + 1
    else
      out[#out + 1], i =
        { left = { line = line, index = i }, right = { line = line, index = i }, context = true }, i + 1
    end
  end
  return out
end

local function append_half(spans, line, ranges, kind, row_bg, num, code_w, bar_style)
  spans[#spans + 1] = span(" " .. num .. " ", "muted")
  spans[#spans + 1] = row_bg and { text = "▎ ", style = bar_style, background = row_bg } or span("▎ ", bar_style)
  for _, part in ipairs(M.fit_cell_spans(M.styled_code_spans(line, ranges, kind, row_bg), code_w, row_bg)) do
    spans[#spans + 1] = part
  end
end

function M.split_line(pair, ranges, opts)
  local digits = opts.digits or 2
  local empty, fmt = string.rep(" ", digits), "%" .. digits .. "d"
  local half = math.floor((opts.width - 3) / 2)
  local gutter_w = digits + 4
  local code_w = math.max(10, half - gutter_w)
  local left, right, spans = pair.left and pair.left.line, pair.right and pair.right.line, {}

  if pair.context and left then
    append_half(
      spans,
      left,
      nil,
      "context",
      nil,
      left.old_line and fmt:format(left.old_line) or empty,
      code_w,
      "border"
    )
    spans[#spans + 1] = span(" │ ", "window.separator")
    append_half(
      spans,
      left,
      nil,
      "context",
      nil,
      left.new_line and fmt:format(left.new_line) or empty,
      code_w,
      "border"
    )
  else
    if left then
      append_half(
        spans,
        left,
        ranges and ranges[left.source],
        "removed",
        "diff.removed",
        left.old_line and fmt:format(left.old_line) or empty,
        code_w,
        "removed"
      )
    else
      spans[#spans + 1] = span(string.rep(" ", half), "muted")
    end
    spans[#spans + 1] = span(" │ ", "window.separator")
    if right then
      append_half(
        spans,
        right,
        ranges and ranges[right.source],
        "added",
        "diff.added",
        right.new_line and fmt:format(right.new_line) or empty,
        code_w,
        "success"
      )
    else
      spans[#spans + 1] = span(string.rep(" ", half), "muted")
    end
  end

  local primary = right or left
  spans.kind = primary and primary.kind or "context"
  spans.last = primary and primary.last or true
  spans.old_line, spans.new_line = left and left.old_line or nil, right and right.new_line or nil
  return spans, half, gutter_w
end

---Emit a hunk header plus all unified or Side-by-Side code rows into a document builder.
function M.emit_hunk(file_path, hunk, add, opts)
  local lines, ranges = M.highlight(file_path, hunk)
  local digits = opts.digits or M.max_digits { hunk }
  local split = opts.layout == "split" and opts.width and opts.width >= 88

  local hrow =
    add(M.hunk_header(hunk, { width = opts.header_width, fallback_raw = opts.fallback_raw }), hunk.key, hunk.key)
  hrow.hunk, hrow.kind, hrow.source = hunk.key, "hunk", hunk.lines[1]
  if opts.on_header then
    opts.on_header(hrow)
  end

  if split then
    for idx, pair in ipairs(M.build_split_pairs(lines, 2)) do
      local spans, half, gutter_w = M.split_line(pair, ranges, { width = opts.width, digits = digits })
      local left, right = pair.left and pair.left.line, pair.right and pair.right.line
      local primary = right or left
      local side = (right and right.new_line and ("R" .. right.new_line))
        or (left and left.old_line and ("L" .. left.old_line))
        or ("p" .. idx)
      local id = opts.split_id and opts.split_id(side, idx) or ("patch:" .. side .. ":" .. hunk.key)
      local row = add(spans, nil, id)
      row.parent, row.split_row, row.hunk, row.kind = hunk.key, true, hunk.key, spans.kind
      row.old_line, row.new_line = spans.old_line, spans.new_line
      row.source = primary and hunk.lines[primary.source] or nil
      row.left_source = left and hunk.lines[left.source] or nil
      row.right_source = right and hunk.lines[right.source] or nil
      if opts.on_row then
        opts.on_row(row, { split_half = half, indent = gutter_w - 1 })
      end
    end
    return
  end

  for index = 2, #lines do
    local line = lines[index]
    local side = line.new_line and ("R" .. line.new_line) or (line.old_line and ("L" .. line.old_line))
    local id = opts.row_id and opts.row_id(side, index) or ("patch:" .. (side or ("note" .. index)) .. ":" .. hunk.key)
    local styled = M.unified_line(line, ranges, {
      digits = digits,
      dual_numbers = opts.dual_numbers,
      lead = opts.lead or " ",
    })
    local row = add(styled, nil, id)
    row.parent, row.hunk, row.kind = hunk.key, hunk.key, line.kind
    row.old_line, row.new_line = line.old_line, line.new_line
    row.source = hunk.lines[line.source]
    if opts.on_row then
      opts.on_row(row, { indent = styled.gutter_width })
    end
  end
end

function M.source_line(row, id, sub, parts)
  local line = row.line
  return {
    id = id,
    spans = M.sanitize_spans(parts or line, sub),
    version = row.source and (row.source.raw or row.source.text),
    background = line.background,
    padding = line.padding == true,
    prefix = line.prefix_spans or (line.prefix and span(M.display(line.prefix, sub), "muted")),
    continuation = line.continuation_span or (line.continuation and span(M.display(line.continuation, sub), "muted")),
  }
end

function M.pack(doc, standalone, sub)
  local items, chunks = {}, {}
  doc.line_targets = chunks
  local chunk, last_hunk, sequence
  for index, row in ipairs(doc.rows) do
    local source = row.source or row.split_row
    if source and row.hunk and row.id ~= row.hunk and not row.fold and not row.discussions and not row.comment then
      if not chunk or row.hunk ~= last_hunk then
        sequence = row.hunk == last_hunk and sequence + 1 or 1
        last_hunk = row.hunk
        chunk = {
          id = row.hunk .. ":body:" .. sequence,
          parent = row.parent,
          foldable = false,
          folded = false,
          wrap_words = false,
          lines = {},
        }
        items[#items + 1] = chunk
        chunks[chunk.id] = { first = index }
        doc.targets[chunk.id] = row
      end
      local n = #chunk.lines + 1
      chunks[chunk.id].count = n
      chunk.lines[n] = M.source_line(row, tostring(n), sub)
    else
      chunk = nil
      items[#items + 1] = standalone(row)
      doc.targets[row.id] = row
    end
    if source and row.hunk then
      doc.ends[row.hunk] = items[#items].id
    end
    if source and not row.line.clock and not row.line.images then
      row.line = nil
    end
  end
  doc.buffer:replace(items)
end

function M.lookup_row(doc, pos)
  if not doc or not pos then
    return nil
  end
  if type(pos) == "string" then
    return doc.targets and doc.targets[pos] or nil
  end
  if pos.item and pos.line and doc.line_targets then
    local chunk, offset = doc.line_targets[pos.item], tonumber(pos.line)
    if chunk and offset and offset >= 1 and offset <= chunk.count then
      return doc.rows[chunk.first + offset - 1]
    end
  end
  return pos.item and doc.targets and doc.targets[pos.item] or nil
end

---Resolve the current hunk as a line range for the `ih` text object.
function M.hunk_range(ctx, doc)
  local row = M.lookup_row(doc, ctx.cursor)
  local key = row and row.hunk
  if not key then
    return ctx:no_target()
  end
  local first = ctx.document:item_bounds(key)
  local _, last = ctx.document:item_bounds(doc.ends[key])
  if not first or not last then
    return ctx:no_target()
  end
  return ctx:range(first, last, "line", "inclusive")
end

---Export selected document rows as raw unified patch text when diff rows are included.
function M.export_lines(doc, lines)
  local patch, prose = {}, {}
  for _, line in ipairs(lines) do
    local row = M.lookup_row(doc, line)
    if row and row.split_row then
      if row.left_source and row.left_source ~= row.right_source then
        patch[#patch + 1] = row.left_source.raw or row.left_source.text
      end
      local src = row.right_source or row.left_source
      if src then
        patch[#patch + 1] = src.raw or src.text
      end
    elseif row and row.source then
      patch[#patch + 1] = row.source.raw or row.source.text
    else
      prose[#prose + 1] = line.text
    end
  end
  return table.concat(#patch > 0 and patch or prose, "\n")
end

---Compute shared File Rail and Side-by-Side layout metrics for a diff view.
function M.layout(view, width, file_count)
  local show_rail = file_count > 1 and ((view.rail == true and width >= 76) or (view.rail == nil and width >= 108))
  local rail_width = show_rail and math.min(32, math.max(22, math.floor(width * 0.24))) or 0
  local doc_width = show_rail and (width - rail_width - 1) or width
  local effective_layout = (view.layout == "split" and doc_width >= 88) and "split" or "unified"
  view.last_width, view.last_doc_width, view.doc_width, view.effective_layout =
    width, doc_width, doc_width, effective_layout
  return {
    show_rail = show_rail,
    rail_width = rail_width,
    doc_width = doc_width,
    effective_layout = effective_layout,
    dual_numbers = doc_width >= 72,
  }
end

---Toggle Side-by-Side vs. Unified layout on a view.
function M.toggle_layout(view, label)
  local next_layout = view.layout == "split" and "unified" or "split"
  if next_layout == "split" and (view.doc_width or view.last_doc_width or 0) < 88 then
    naive.notify("Widen or zoom (<C-w>z) the " .. (label or "diff") .. " window for side-by-side view")
    return nil
  end
  view.layout, view.effective_layout = next_layout, next_layout
  return next_layout
end

---Toggle the left File Rail on a view.
function M.toggle_rail(view)
  view.rail = view.rail == nil and not (view.last_width and view.last_width >= 108) or not view.rail
  ui.redraw()
end

local function compact_dir_label(label, max_width)
  if naive.str.width(label) <= max_width then
    return label
  end
  local segs = {}
  for seg in label:gmatch("[^/]+") do
    segs[#segs + 1] = seg
  end
  for start = 2, #segs do
    local candidate = "…/" .. table.concat(segs, "/", start)
    if naive.str.width(candidate) <= max_width then
      return candidate
    end
  end
  return naive.str.truncate(segs[#segs] or label, max_width)
end

local function compact_dir(node)
  local label = node.name
  while #node.files == 0 and #node.dir_order == 1 do
    local next_name = node.dir_order[1]
    node = node.dirs[next_name]
    label = label .. "/" .. next_name
  end
  return label, node
end

local function first_file_index(node)
  if #node.files > 0 then
    return node.files[1].index
  end
  for _, name in ipairs(node.dir_order) do
    local idx = first_file_index(node.dirs[name])
    if idx then
      return idx
    end
  end
  return nil
end

---Build a compacted directory tree model for the diff File Rail.
---@param entries table[]
---@return {rows: table[], file_to_row: table<integer, integer>, count: integer}
function M.build_rail_tree(entries)
  local root = { dirs = {}, dir_order = {}, files = {} }
  for i, entry in ipairs(entries or {}) do
    local clean = M.display(entry.path or "")
    local parts = {}
    for seg in clean:gmatch("[^/]+") do
      parts[#parts + 1] = seg
    end
    local node = root
    for d = 1, #parts - 1 do
      local seg = parts[d]
      local child = node.dirs[seg]
      if not child then
        child = { name = seg, dirs = {}, dir_order = {}, files = {} }
        node.dirs[seg] = child
        node.dir_order[#node.dir_order + 1] = seg
      end
      node = child
    end
    node.files[#node.files + 1] = {
      index = i,
      entry = entry,
      name = parts[#parts] or clean,
    }
  end

  local rows, file_to_row = {}, {}
  local function emit(node, depth, parent_row)
    for _, f in ipairs(node.files) do
      rows[#rows + 1] = {
        kind = "file",
        depth = depth,
        index = f.index,
        entry = f.entry,
        name = f.name,
        parent_row = parent_row,
      }
      file_to_row[f.index] = #rows
    end
    table.sort(node.dir_order)
    for _, seg in ipairs(node.dir_order) do
      local label, target = compact_dir(node.dirs[seg])
      local dir_row = #rows + 1
      rows[dir_row] = {
        kind = "dir",
        depth = depth,
        label = label,
        first_index = first_file_index(target),
      }
      emit(target, depth + 1, dir_row)
    end
  end
  emit(root, 0, nil)
  return { rows = rows, file_to_row = file_to_row, count = #(entries or {}) }
end

local function rail_window_start(tree, active_row, avail)
  local total = #tree.rows
  if avail <= 0 or total <= avail then
    return 1
  end
  local max_start = total - avail + 1
  local target = active_row or 1
  local row = tree.rows[target]
  local desired = target - math.floor(avail / 3)
  if row and row.parent_row and target - row.parent_row < avail and desired > row.parent_row then
    desired = row.parent_row
  end
  return math.max(1, math.min(max_start, desired))
end

local function attach_click(row, on_select, target_index)
  if not on_select or not target_index then
    return row
  end
  local click = function()
    on_select(target_index)
  end
  for _, part in ipairs(row) do
    part.on_click = click
  end
  return row
end

local function render_rail_row(item, rail_width, active_index, on_select)
  local indent = math.min(6, item.depth * 2)
  local lead = string.rep(" ", indent + 1)
  if item.kind == "dir" then
    local room = math.max(4, rail_width - indent - 4)
    local label = compact_dir_label(item.label, room)
    local pad = math.max(0, rail_width - indent - 3 - naive.str.width(label))
    local row = {
      span(lead .. "▾ ", "muted"),
      span(label, "muted"),
      background = "panel",
    }
    if pad > 0 then
      row[#row + 1] = span(string.rep(" ", pad))
    end
    return attach_click(row, on_select, item.first_index)
  end
  local entry = item.entry
  local selected, reviewed = item.index == active_index, entry.reviewed == true
  local badge, badge_style = M.status_badge(entry.status)
  local adds, dels = entry.additions or 0, entry.deletions or 0
  local stat = (adds > 0 and ("+" .. adds) or "")
    .. (adds > 0 and dels > 0 and " " or "")
    .. (dels > 0 and ("−" .. dels) or "")
  local dot_w = entry.has_comment and 2 or 0
  local stat_w = naive.str.width(stat)
  local prefix_w = indent + 3
  local show_stats = stat_w > 0 and (rail_width - prefix_w - stat_w - dot_w - 2) >= 8
  local right_w = dot_w + (show_stats and stat_w or 0)
  local name_room = math.max(4, rail_width - prefix_w - right_w - 2)
  local label = naive.str.truncate(item.name, name_room)
  local pad = math.max(1, rail_width - prefix_w - naive.str.width(label) - right_w - 1)
  local bg = selected and "selected" or "panel"
  local row = {
    span(lead),
    span(reviewed and "✓" or badge, reviewed and "success" or badge_style, true),
    span(" "),
    span(label, reviewed and "muted" or "text", selected),
    span(string.rep(" ", pad)),
    background = bg,
  }
  if entry.has_comment then
    row[#row + 1] = span("● ", "warning")
  end
  if show_stats then
    if adds > 0 then
      row[#row + 1] = span("+" .. adds, "success")
    end
    if dels > 0 then
      row[#row + 1] = span((adds > 0 and " " or "") .. "−" .. dels, "removed")
    end
  end
  row[#row + 1] = span(" ")
  return attach_click(row, on_select, item.index)
end

function M.file_rail(entries, opts)
  local rail_width, active_index = opts.width, opts.active_index or 1
  local tree = opts.tree or M.build_rail_tree(entries)
  local active_row = tree.file_to_row[active_index] or 1
  return ui.text(function(width, height)
    local w = width or rail_width
    local h = height or (#tree.rows + 1)
    local avail = math.max(0, h - 1)
    local start = rail_window_start(tree, active_row, avail)
    local left = { span(" Files", "muted", true), span(" (" .. tree.count .. ")", "muted") }
    local right = (#tree.rows > avail and tree.count > 0)
        and { span(active_index .. "/" .. tree.count .. " ", "muted") }
      or {}
    local head = M.align_row(left, right, w)
    head.background = "panel"
    local lines = { head }
    local stop = math.min(#tree.rows, start + avail - 1)
    for idx = start, stop do
      lines[#lines + 1] = render_rail_row(tree.rows[idx], w, active_index, opts.on_select)
    end
    local blank = { span(string.rep(" ", w)), background = "panel" }
    while #lines < h do
      lines[#lines + 1] = blank
    end
    return lines
  end, {
    key = opts.key or "diff-rail",
    width = rail_width,
    background = "panel",
    dim_with = opts.dim_with,
  })
end

function M.wrap_rail(layout, entries, doc_node, opts)
  if not layout.show_rail then
    return doc_node
  end
  local sep = ui.text(function(_, height)
    local rows = {}
    for i = 1, height do
      rows[i] = { span("│", "window.separator") }
    end
    return rows
  end, { key = (opts.key or "diff-rail") .. "-sep", width = 1, dim_with = opts.dim_with })
  return ui.row {
    M.file_rail(entries, {
      width = layout.rail_width,
      active_index = opts.active_index,
      tree = opts.tree,
      key = opts.key,
      dim_with = opts.dim_with,
      on_select = opts.on_select,
    }),
    sep,
    doc_node,
  }
end

return M
