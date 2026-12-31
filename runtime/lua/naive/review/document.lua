local api = require("naive.review.api")
local ui = require("naive.ui")
local images = require("naive.review.images")
local viewer = require("naive.images")
local markdown = require("naive.markdown")
local checks = require("naive.review.checks")
local frames = require("naive.review.frames")
local rows = require("naive.review.rows")
local order = require("naive.review.order")
local render = require("naive.diff.render")
local M = {}

M.hunk = render.hunk_range

function M.key(pr)
  return pr.tab == "Diff" and order.shown(pr) and "Reading" or pr.tab
end

local function gutter(row, parts)
  local prefix = row.edge == "top" and "" or " "
  if row.fold then
    if row.line.indent then
      prefix = prefix .. row.line.indent
      table.remove(parts, 1)
    end
    local space, rest = parts[1].text:match("^(%s*)▾ (.*)$")
    if space then
      prefix = prefix .. space
      parts[1] = ui.span(rest, parts[1].style, parts[1].bold)
    end
    local open, closed = ui.span(prefix .. "▾ ", "accent"), ui.span(prefix .. "▸ ", "muted")
    return { open = open, closed = closed }
  end
  if row.split_row then
    return nil
  end
  if row.source then
    if row.line.prefix_spans then
      return nil
    end
    prefix = prefix .. "  " .. (row.line.gutter or "")
  elseif row.line.indent then
    prefix = prefix .. row.line.indent
    table.remove(parts, 1)
  end
  if row.edge == "reply" then
    return { open = ui.span("── ", "border") }
  end
  return { open = ui.span(prefix, row.line.background or "muted") }
end

function M.get(pr)
  local key = M.key(pr)
  local input = pr.inputs[key]:get()
  local layout = (key == "Diff" or key == "Reading") and (pr.effective_layout or "unified") or "unified"
  local width = layout == "split" and pr.doc_width or nil
  local cached = pr.documents[key]
  if cached and cached.input == input and cached.layout == layout and cached.width == width then
    return cached
  end
  local doc = {
    input = input,
    buffer = pr.buffers[key],
    rows = rows(pr),
    images = {},
    fences = {},
    targets = {},
    ends = {},
    data = pr.data,
    layout = layout,
    width = width,
    needs_decorate = false,
  }
  if key == "Comments" then
    frames.group(doc.rows)
  end
  render.pack(doc, function(row)
    local block = row.code_block or (row.line and row.line.code_block)
    if block then
      doc.fences[block.language] = true
    end
    for _, url in ipairs(row.line.images or {}) do
      local image = images.source(url)
      if image then
        doc.images[image] = true
      end
    end
    if row.code_block or row.fit or row.line.clock or row.line.images then
      doc.needs_decorate = true
    end
    local parts = row.line
    if not row.source and not row.split_row then
      parts = { table.unpack(row.line) }
      table.remove(parts, 1)
    end
    local marker = gutter(row, parts)
    if row.line.activity or row.edge then
      row.used = naive.str.width(marker.open.text) + render.spans_width(parts)
    end
    if row.line.rule then
      parts = {}
    end
    local fold = row.fold
    local closed = fold
      and not (
        fold == "Changes"
        or fold:match("^comment:")
        or fold:match("^thread:")
        or fold:match("^file:")
        or fold:match("^hunk:")
        or fold:match("^step:")
      )
    if fold and fold:match("^file:") and row.generated and pr.files and #pr.files > 1 then
      closed = true
    end
    if fold and row.thread and (fold:match("^thread:") or fold:match("^inline:")) then
      closed = row.hunk ~= nil or row.thread.isResolved or row.thread.isOutdated
    end
    if row.fit then
      return {
        id = row.id,
        parent = row.parent,
        padding_bottom = row.padding_bottom,
        lines = { { id = "image", media = row.media } },
      }
    end
    local line = render.source_line(row, "text", "\u{fffd}", parts)
    line.padding = row.line.prefix ~= nil and row.line.background == "review.code"
    line.fill = row.line.rule and ui.span("─", "muted")
    return {
      id = row.id,
      parent = row.parent,
      folded = closed,
      gap = row.gap,
      padding_bottom = row.padding_bottom,
      gutter = marker,
      wrap_words = row.line.wrap_words or (not row.source and not row.split_row and not row.line.background),
      lines = { line },
    }
  end, "\u{fffd}")
  pr.documents[key] = doc
  return doc
end

function M.same_revision(pr, data)
  return pr.data == data or (pr.data and data and api.same_revision(pr.data, data))
end

function M.same_thread(old, new)
  return new
    and new.id == old.id
    and new.path == old.path
    and new.line == old.line
    and new.startLine == old.startLine
    and new.originalLine == old.originalLine
    and new.diffSide == old.diffSide
    and new.isOutdated == old.isOutdated
end

function M.current(pr, doc, item)
  if not item or not M.same_revision(pr, doc.data) then
    return false
  end
  if pr.documents[M.key(pr)] == doc then
    return true
  end
  local current
  for _, candidate in ipairs(rows(pr)) do
    if candidate.id == item.id then
      current = candidate
      break
    end
  end
  if
    not current
    or current.url ~= item.url
    or current.action ~= item.action
    or current.report ~= item.report
    or current.full ~= item.full
    or current.commit ~= item.commit
    or current.jump ~= item.jump
    or current.reply ~= item.reply
    or current.image ~= item.image
  then
    return false
  end
  if item.discussions then
    for i, thread in ipairs(item.discussions) do
      if not M.same_thread(thread, current.discussions and current.discussions[i]) then
        return false
      end
    end
  end
  if item.thread then
    return M.same_thread(item.thread, current.thread)
  end
  return true
end

local function report_filter(targets, reports)
  return function(id)
    local row = targets[id]
    return row.full == nil or row.full == (reports[row.report_owner or row.parent] == true)
  end
end

function M.mount(pr, width)
  local doc = pr.documents[M.key(pr)]
  if doc and pr.tab == "Comments" then
    if pr.document ~= doc or not pr.report_filter then
      pr.report_filter = report_filter(doc.targets, pr.reports)
    end
  else
    pr.report_filter = nil
  end
  pr.document = doc
  if not doc then
    pr.prepare(pr.id, pr)
    return ui.text({ { ui.span("Loading pull request…", "muted") } }, { dim_with = pr.reader })
  end
  local size = pr.tab == "Comments" and ((width or 0) >= 64 and 3 or 2)
  local decorate = (doc.needs_decorate or (pr.tab ~= "Diff" and pr.tab ~= "Reading"))
      and function(pos, width, cell)
        local row = render.lookup_row(doc, pos)
        if row.code_block then
          markdown.resolve(row.code_block.language, row.code_block.text)
        end
        local style = size and frames.decorate(row, pos, width, size) or nil
        if pos.padding then
          return style
        end
        if row.fit then
          local frame, delay
          if row.image and viewer.is_animated(row.image) then
            frame, delay = viewer.animate(row.image, naive.now_ms())
          end
          local strips, column = row.fit(width, cell, frame)
          style = style or {}
          style.graphics = { { column = column, pixels = strips[pos.row_index].pixels } }
          style.redraw_after = delay
          return style
        end
        if row.line and row.line.clock then
          return { suffix = ui.span("  " .. checks.elapsed(row.line.clock, os.time()), "muted") }
        end
        if row.line and row.line.images then
          pr.gallery.load(row)
        end
        return style
      end
    or nil
  return ui.document {
    key = "review",
    gutters = size and frames.gutters(doc.targets, size) or nil,
    background = pr.tab == "Comments" and "base" or nil,
    title = "Pull request",
    buffer = doc.buffer,
    cursorline = true,
    activate_on_click = true,
    filter = pr.report_filter,
    navigate = pr.navigation[doc.buffer],
    layout_key = pr.tab == "Diff" and function(cursor)
      local row = render.lookup_row(doc, cursor)
      return row and row.file or 0
    end or nil,
    decorate = decorate,
    export_lines = function(lines)
      if pr.documents[M.key(pr)] ~= doc or doc ~= pr.document or not M.same_revision(pr, doc.data) then
        return
      end
      return render.export_lines(doc, lines)
    end,
  }
end

return M
