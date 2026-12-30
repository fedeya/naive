local ui = require("naive.ui")
local render = require("naive.diff.render")

local M = {}

local span = ui.span
local display = render.display
local spans_width = render.spans_width
local align_row = render.align_row
local fit_cell_spans = render.fit_cell_spans

M.status_badge = render.status_badge
M.hunk_range = render.hunk_range

local function clone_span(part, text)
  return { text = text, style = part.style, background = part.background, bold = part.bold, italic = part.italic }
end

local function append_spans(dst, src)
  for _, part in ipairs(src) do
    dst[#dst + 1] = part
  end
end

local function file_stats(file, comment_count, reviewed)
  local parts = {}
  local function push(text, style, sep)
    parts[#parts + 1] = span((#parts > 0 and (sep or "  ") or "") .. text, style)
  end
  if reviewed then
    push("✓ reviewed", "success")
  elseif file.generated then
    push("generated", "muted")
  elseif file.untracked then
    push("untracked", "muted")
  end
  if comment_count > 0 then
    push(comment_count == 1 and "1 comment" or (comment_count .. " comments"), "warning", "  ·  ")
  end
  if file.binary then
    push("binary", "muted")
  else
    if file.additions > 0 then
      push("+" .. file.additions, "success")
    end
    if file.deletions > 0 then
      push("−" .. file.deletions, "removed")
    end
  end
  parts[#parts + 1] = span(" ")
  return parts
end

---Format a comment's line range label (e.g. `L12–15 (old)` or `file`).
---@param comment Naive.DiffComment
---@return string
function M.location_label(comment)
  if not comment.start_line then
    return "file"
  end
  local range = comment.end_line
      and comment.end_line ~= comment.start_line
      and ("L" .. comment.start_line .. "–" .. comment.end_line)
    or ("L" .. comment.start_line)
  return comment.side == "old" and (range .. " (old)") or range
end

local function wrap_spans(spans, max_width)
  if max_width <= 0 then
    return { {} }
  end
  local lines, cur, cur_w = {}, {}, 0
  local function flush()
    lines[#lines + 1], cur, cur_w = cur, {}, 0
  end
  for _, part in ipairs(spans) do
    local text, pos = display(part.text or ""), 1
    while pos <= #text do
      local s, e = text:find("^%s+", pos)
      local is_space = s ~= nil
      if not s then
        s, e = text:find("^%S+", pos)
      end
      local tok = text:sub(s, e)
      local w = naive.str.width(tok)
      if is_space then
        if cur_w > 0 and cur_w + w <= max_width then
          cur[#cur + 1], cur_w = clone_span(part, tok), cur_w + w
        end
      else
        if cur_w > 0 and cur_w + w > max_width then
          flush()
        end
        while #tok > 0 do
          local rw, room = naive.str.width(tok), max_width - cur_w
          if rw <= room then
            cur[#cur + 1], cur_w, tok = clone_span(part, tok), cur_w + rw, ""
          else
            local piece = naive.str.truncate(tok, math.max(1, room))
            if piece == "" or #piece >= #tok then
              piece = tok:sub(1, 1)
            end
            cur[#cur + 1] = clone_span(part, piece)
            flush()
            tok = tok:sub(#piece + 1)
          end
        end
      end
      pos = e + 1
    end
  end
  if cur_w > 0 or #lines == 0 then
    lines[#lines + 1] = cur
  end
  return lines
end

local function render_comment(comment, parent, add, doc, opts)
  opts = opts or {}
  local key, split_half = "comment:" .. comment.id, opts.split_half
  local outline = comment.resolved and "border"
    or (comment.changed and "info" or (comment.outdated and "removed" or "border"))
  local indent = math.min(split_half and 5 or 6, math.max(1, opts.indent or 4))
  local box_w = split_half and math.max(18, math.min(56, split_half - indent - 1))
    or math.max(20, math.min(64, (opts.width or 72) - indent - 1))
  local inner = math.max(10, box_w - 4)

  local function frame_row(card)
    local out = {}
    if split_half then
      local left_pad = string.rep(" ", indent)
      local right_pad = string.rep(" ", math.max(0, split_half - indent - box_w))
      if comment.side == "old" then
        out[#out + 1] = span(left_pad)
        append_spans(out, card)
        if #right_pad > 0 then
          out[#out + 1] = span(right_pad)
        end
        out[#out + 1] = span(" │ ", "window.separator")
        out[#out + 1] = span(string.rep(" ", split_half))
      else
        out[#out + 1] = span(string.rep(" ", split_half))
        out[#out + 1] = span(" │ ", "window.separator")
        out[#out + 1] = span(left_pad)
        append_spans(out, card)
      end
      return out
    end
    out[1] = span(string.rep(" ", indent))
    append_spans(out, card)
    return out
  end

  local function boxed(parts)
    local card = { span("│ ", outline) }
    append_spans(card, parts)
    card[#card + 1] = span(" │", outline)
    return frame_row(card)
  end

  local function add_card(line, fold, id, row_parent)
    local row = add(line, nil, fold, id)
    row.parent, row.comment, row.comment_id = row_parent, comment, comment.id
    row.file_path, row.split_row = comment.path, split_half ~= nil
    return row
  end

  local first_line = display((comment.body or ""):match("[^\n]*") or "")
  local c_prefix, c_style = box_w >= 32 and " You commented · " or " You · ", "text"
  if comment.resolved then
    c_prefix, c_style = box_w >= 32 and " ✓ Resolved · " or " ✓ ", "success"
  elseif comment.changed then
    c_prefix, c_style = box_w >= 38 and " You commented · updated · " or " Updated · ", "info"
  end
  local preview = naive.str.truncate(first_line, math.max(1, box_w - 5 - naive.str.width(c_prefix)))
  local dash = math.max(1, box_w - 4 - naive.str.width(c_prefix) - naive.str.width(preview))
  local c_outline = comment.resolved and "muted"
    or (comment.changed and "info" or (comment.outdated and "removed" or "muted"))

  local head = add_card(
    frame_row {
      span("╭─", c_outline),
      span(c_prefix, c_style, true),
      span(preview .. " ", "muted"),
      span(string.rep("─", dash) .. "╮", c_outline),
    },
    key,
    key,
    parent
  )
  head.expanded = frame_row { span("╭" .. string.rep("─", box_w - 2) .. "╮", outline) }
  head.default_folded = comment.resolved == true
  doc.comments[#doc.comments + 1] = key

  local show_loc = not opts.attached
    or comment.outdated
    or (comment.end_line and comment.start_line and comment.end_line ~= comment.start_line)
  local loc = show_loc and (" · " .. M.location_label(comment)) or ""
  local status, s_style = "", "muted"
  if comment.resolved then
    status, s_style = "✓ resolved", "success"
  elseif comment.changed then
    status, s_style = inner >= 36 and "updated · R resolve" or "updated", "info"
  elseif comment.outdated then
    status, s_style = "outdated", "removed"
  elseif comment.sent then
    status, s_style = "in draft", "muted"
  end

  local h_left = { span("You commented", "text", true) }
  if loc ~= "" then
    local room = inner - 13 - naive.str.width(status) - (status ~= "" and 2 or 0)
    if room >= 4 then
      h_left[#h_left + 1] = span(naive.str.truncate(loc, room), "muted")
    end
  end
  local lw, rw = spans_width(h_left), naive.str.width(status)
  local h_inner = {}
  if lw + rw + (rw > 0 and 1 or 0) <= inner then
    append_spans(h_inner, h_left)
    if inner - lw - rw > 0 then
      h_inner[#h_inner + 1] = span(string.rep(" ", inner - lw - rw))
    end
    if rw > 0 then
      h_inner[#h_inner + 1] = span(status, s_style)
    end
  else
    h_inner = fit_cell_spans(h_left, inner)
  end

  add_card(boxed(h_inner), nil, key .. ":head", key)
  add_card(frame_row { span("├" .. string.rep("─", box_w - 2) .. "┤", outline) }, nil, key .. ":sep", key)

  local body_lines = ui.markdown(comment.body, nil, { logical = true })
  if #body_lines == 0 then
    body_lines = { { span(display(comment.body), "text") } }
  end
  local body_idx = 0
  for _, raw_line in ipairs(body_lines) do
    for _, wline in ipairs(wrap_spans(raw_line, inner)) do
      body_idx = body_idx + 1
      add_card(boxed(fit_cell_spans(wline, inner)), nil, key .. ":body:" .. body_idx, key)
    end
  end
  add_card(frame_row { span("╰" .. string.rep("─", box_w - 2) .. "╯", outline) }, nil, key .. ":end", key)
end

---Inspect whether a comment's anchor exists in the parsed diff and return its current line text.
---@param comment Naive.DiffComment
---@param files Naive.DiffFile[]
---@return boolean anchored
---@return string? current_text
function M.anchor_snapshot(comment, files)
  for _, file in ipairs(files) do
    if file.path == comment.path then
      if not comment.start_line then
        return true, nil
      end
      local side = comment.side == "old" and "old_line" or "new_line"
      local start_line, end_line = comment.start_line, comment.end_line or comment.start_line
      local found_end, matched = false, {}
      for _, hunk in ipairs(file.hunks) do
        for _, line in ipairs(hunk.lines) do
          local num = line[side]
          if num and num >= start_line and num <= end_line then
            matched[#matched + 1] = line.text or ""
            found_end = found_end or num == end_line
          end
        end
      end
      if found_end then
        return true, table.concat(matched, "\n")
      end
      return false, nil
    end
  end
  return false, nil
end

---Check whether a comment still anchors to a present file/line in the diff.
---@param comment Naive.DiffComment
---@param files Naive.DiffFile[]
---@return boolean
function M.is_anchored(comment, files)
  local anchored = M.anchor_snapshot(comment, files)
  return anchored
end

local function gutter_for(row)
  if row.fold and not row.comment then
    return { open = span(" ▾ ", row.hunk and "muted" or "accent"), closed = span(" ▸ ", "muted") }
  end
  if row.comment or row.source or row.split_row then
    return nil
  end
  return { open = span("  ", "muted") }
end

local function empty_message(model)
  local spec = require("naive.diff.git").parse_args(model.base)
  local suffix = #spec.paths > 0 and (" in " .. table.concat(spec.paths, " ")) or ""
  if spec.mode == "staged" then
    return "No staged changes" .. suffix .. "."
  elseif spec.mode == "all" then
    return "No uncommitted changes" .. suffix .. "."
  elseif spec.mode == "range" or spec.mode == "commit" then
    return "No changes in " .. spec.label .. "."
  elseif spec.mode == "base" and spec.ref then
    return "No changes since " .. spec.ref .. suffix .. "."
  end
  return suffix ~= "" and ("No unstaged changes" .. suffix .. ".") or "Working tree is clean."
end

local function collect_attached(bucket, old_line, new_line, emitted)
  local attached = {}
  if not bucket then
    return attached
  end
  for _, key in ipairs { old_line and ("L" .. old_line) or false, new_line and ("R" .. new_line) or false } do
    if key and bucket.lines[key] then
      for _, comment in ipairs(bucket.lines[key]) do
        if not emitted[comment.id] then
          emitted[comment.id] = true
          attached[#attached + 1] = comment
        end
      end
    end
  end
  return attached
end

---Build or return the cached document snapshot for a diff model.
---@param model table
---@param opts? {layout?: "unified"|"split", width?: integer, dual_numbers?: boolean}
---@return table
function M.build(model, opts)
  opts = opts or {}
  local layout = opts.layout or (model.doc and model.doc.layout) or "unified"
  local width = opts.width or (model.doc and model.doc.width) or nil
  local dual_numbers = opts.dual_numbers
  if dual_numbers == nil then
    dual_numbers = width ~= nil and width >= 72
  end
  if
    model.doc
    and model.doc.revision == model.revision
    and model.doc.layout == layout
    and model.doc.width == width
    and model.doc.dual_numbers == dual_numbers
  then
    return model.doc
  end

  local doc = {
    buffer = model.buffer,
    rows = {},
    targets = {},
    line_targets = {},
    order = {},
    files = {},
    hunks = {},
    comments = {},
    ends = {},
    revision = model.revision,
    layout = layout,
    width = width,
    dual_numbers = dual_numbers,
  }

  local ids = {}
  local function add(line, style, fold, id)
    if type(line) == "string" then
      line = { span(display(line), style) }
    end
    local key = id or fold
    if not key then
      local parts = {}
      for i, part in ipairs(line) do
        parts[i] = part.text
      end
      local label = table.concat(parts)
      ids[label] = (ids[label] or 0) + 1
      key = "row:" .. ids[label] .. ":" .. label
    end
    local row = { id = key, fold = fold, line = line }
    doc.rows[#doc.rows + 1] = row
    doc.targets[key], doc.order[key] = row, #doc.rows
    return row
  end

  local by_file, orphan_comments, present = {}, {}, {}
  for _, file in ipairs(model.files or {}) do
    present[file.path] = true
  end
  for _, comment in ipairs(model.comments or {}) do
    if present[comment.path] then
      local bucket = by_file[comment.path]
      if not bucket then
        bucket = { count = 0, file_level = {}, lines = {} }
        by_file[comment.path] = bucket
      end
      if not comment.resolved then
        bucket.count = bucket.count + 1
      end
      if not comment.start_line or comment.outdated then
        bucket.file_level[#bucket.file_level + 1] = comment
      else
        local akey = (comment.side == "old" and "L" or "R") .. (comment.end_line or comment.start_line)
        bucket.lines[akey] = bucket.lines[akey] or {}
        bucket.lines[akey][#bucket.lines[akey] + 1] = comment
      end
    else
      orphan_comments[#orphan_comments + 1] = comment
    end
  end

  if model.error then
    add("Could not load git diff", "warning", nil, "status:error")
    for i, line in ipairs(ui.markdown(model.error, nil, { logical = true })) do
      add(line, nil, nil, "status:error:" .. i)
    end
  elseif not model.loaded then
    add("Loading git diff…", "muted", nil, "status:loading")
  elseif #(model.files or {}) == 0 then
    add(empty_message(model), "muted", nil, "status:empty")
  else
    local emitted = {}
    for file_index, file in ipairs(model.files) do
      local bucket = by_file[file.path]
      local reviewed = model.reviewed and model.reviewed[file.path] == true
      local badge, badge_style = M.status_badge(file.status)
      local clean_path = display(file.path)
      local stats_spans = file_stats(file, bucket and bucket.count or 0, reviewed)
      local avail = width and math.max(20, width - 4) or nil
      local clipped = avail and naive.str.truncate(clean_path, math.max(10, avail - spans_width(stats_spans) - 5))
        or clean_path
      local dir, name = clipped:match("^(.-)([^/]+)$")
      local title = {
        span(reviewed and "✓" or badge, reviewed and "success" or badge_style, true),
        span("  "),
        span(dir or "", "muted"),
        span(name or clipped, reviewed and "muted" or "text", not reviewed),
      }
      if file.status == "renamed" and file.old_path and file.old_path ~= file.path then
        local rem = avail and (avail - spans_width(title) - spans_width(stats_spans) - 6) or 40
        if rem >= 6 then
          title[#title + 1] = span("  ← " .. naive.str.truncate(display(file.old_path), rem), "muted")
        end
      end
      local header_line = align_row(title, stats_spans, avail)
      header_line.background = "diff.file"
      local header = add(header_line, nil, file.key, file.key)
      header.file_index, header.file_path = file_index, file.path
      header.gap, header.default_folded = file_index > 1 and 1 or 0, reviewed or file.generated
      doc.files[#doc.files + 1] = file.key

      for _, comment in ipairs(bucket and bucket.file_level or {}) do
        render_comment(comment, file.key, add, doc, { width = width, indent = 3, attached = false })
      end

      if file.binary or #file.hunks == 0 then
        local row = add(
          file.binary and "  Binary file changed" or "  No line changes",
          "muted",
          nil,
          (file.binary and "binary:" or "empty:") .. file.key
        )
        row.parent, row.file_index, row.file_path = file.key, file_index, file.path
      else
        local digits = render.max_digits(file.hunks)
        for hunk_index, hunk in ipairs(file.hunks) do
          doc.hunks[#doc.hunks + 1] = hunk.key
          render.emit_hunk(file.path, hunk, function(line, fold, id)
            return add(line, nil, fold, id)
          end, {
            layout = layout,
            width = width,
            header_width = width,
            digits = digits,
            dual_numbers = dual_numbers,
            split_id = function(side, idx)
              return "split:" .. side .. ":" .. idx .. ":" .. hunk.key
            end,
            row_id = function(side, index)
              return "patch:" .. (side or ("n" .. index)) .. ":" .. index .. ":" .. hunk.key
            end,
            on_header = function(hrow)
              hrow.parent, hrow.file_index, hrow.file_path, hrow.hunk_index =
                file.key, file_index, file.path, hunk_index
              doc.ends[hunk.key] = hrow.id
            end,
            on_row = function(row, info)
              row.file_index, row.file_path, row.hunk_index = file_index, file.path, hunk_index
              doc.ends[hunk.key] = row.id
              local attached = collect_attached(bucket, row.old_line, row.new_line, emitted)
              if #attached > 0 then
                row.attached_comments = attached
                for _, comment in ipairs(attached) do
                  render_comment(comment, hunk.key, add, doc, {
                    width = width,
                    indent = info.indent,
                    split_half = info.split_half,
                    attached = true,
                  })
                end
              end
            end,
          })
        end
      end
    end
  end

  if #orphan_comments > 0 then
    local label = #orphan_comments == 1 and "1 outdated comment" or (#orphan_comments .. " outdated comments")
    local hline = align_row(
      { span("Outdated comments", "warning", true) },
      { span(label .. " ", "muted") },
      width and (width - 4) or nil
    )
    hline.background = "diff.file"
    add(hline, nil, "outdated", "outdated").gap = 1
    for _, comment in ipairs(orphan_comments) do
      render_comment(comment, "outdated", add, doc, { width = width, indent = 3, attached = false })
    end
  end

  local function make_source_line(row, line_id)
    local source = row.source and (row.source.raw or row.source.text)
    local line = row.line
    return {
      id = line_id,
      spans = render.sanitize_spans(line),
      version = source,
      background = line.background,
      padding = line.padding == true,
      prefix = line.prefix_spans or (line.prefix and span(display(line.prefix), "muted")),
      continuation = line.continuation_span or (line.continuation and span(display(line.continuation), "muted")),
    }
  end

  local items, chunk_seq = {}, {}
  local open_item, open_hunk, open_map
  local function flush_chunk()
    open_item, open_hunk, open_map = nil, nil, nil
  end
  for _, row in ipairs(doc.rows) do
    local packable = row.hunk
      and row.kind ~= "hunk"
      and not row.fold
      and not row.comment
      and (row.source or row.split_row)
    if packable then
      if open_hunk ~= row.hunk then
        local seq = (chunk_seq[row.hunk] or 0) + 1
        chunk_seq[row.hunk] = seq
        local chunk_id = row.hunk .. ":body:" .. seq
        open_map = {}
        open_item = {
          id = chunk_id,
          parent = row.parent,
          foldable = false,
          folded = false,
          wrap_words = false,
          lines = {},
        }
        open_hunk = row.hunk
        items[#items + 1] = open_item
        doc.line_targets[chunk_id] = open_map
        doc.targets[chunk_id] = row
        doc.ends[row.hunk] = chunk_id
      end
      local line_id = tostring(#open_item.lines + 1)
      open_item.lines[#open_item.lines + 1] = make_source_line(row, line_id)
      open_map[line_id] = row
      if row.attached_comments then
        flush_chunk()
      end
    else
      flush_chunk()
      local source = row.source and (row.source.raw or row.source.text)
      items[#items + 1] = {
        id = row.id,
        parent = row.parent,
        folded = row.default_folded == true,
        gap = row.gap,
        padding_top = row.padding_top,
        padding_bottom = row.padding_bottom,
        gutter = gutter_for(row),
        expanded = row.expanded and render.sanitize_spans(row.expanded) or nil,
        wrap_words = not source and not row.split_row and not row.comment and not row.line.background,
        lines = { make_source_line(row, "text") },
      }
      if row.hunk and row.kind ~= "hunk" then
        doc.ends[row.hunk] = row.id
      end
    end
  end

  doc.buffer:replace(items)
  for _, row in ipairs(doc.rows) do
    row.line, row.expanded = nil, nil
  end
  items = nil
  if #doc.rows > 1000 then
    collectgarbage("collect")
  end
  model.doc = doc
  return doc
end

---Resolve a document row from a cursor/target position table or item ID.
---@param doc table?
---@param pos table|string?
---@return table?
function M.row_at(doc, pos)
  if not doc or not pos then
    return nil
  end
  if type(pos) == "string" then
    return doc.targets[pos]
  end
  if pos.item and pos.line and doc.line_targets then
    local by_line = doc.line_targets[pos.item]
    if by_line and by_line[pos.line] then
      return by_line[pos.line]
    end
  end
  return pos.item and doc.targets[pos.item] or nil
end

---Mount the `ui.document` node for a diff view.
---@param view table
---@return Naive.Node
function M.mount(view)
  local model = view.model
  local doc = model.doc
  view.document = doc
  if not doc then
    return ui.text({ { span("Loading git diff…", "muted") } }, { dim_with = view.reader })
  end
  return ui.document {
    key = "diff",
    title = "Diff",
    buffer = doc.buffer,
    cursorline = true,
    activate_on_click = true,
    navigate = view.navigation[doc.buffer],
    layout_key = function(cursor)
      local row = cursor and M.row_at(doc, cursor)
      if not row then
        return ""
      end
      return (row.file_index or 0)
        .. ":"
        .. (row.hunk_index or 0)
        .. ":"
        .. (row.comment_id or (row.attached_comments and 1 or 0))
    end,
    export_lines = function(lines)
      if model.doc == doc then
        return render.export_lines(doc, lines)
      end
    end,
  }
end

return M
