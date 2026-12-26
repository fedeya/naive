local ui = require("naive.ui")
local rows = require("naive.review.rows")
local order = require("naive.review.order")
local M = {}

function M.key(pr)
  return pr.tab == "Diff" and order.shown(pr) and "Reading" or pr.tab
end

local function gutter(row, parts)
  local prefix = " "
  if row.fold then
    local space, rest = parts[1].text:match("^(%s*)▾ (.*)$")
    if space then
      prefix = prefix .. space
      parts[1] = ui.span(rest, parts[1].style, parts[1].bold)
    end
    return { open = ui.span(prefix .. "▾ ", "accent"), closed = ui.span(prefix .. "▸ ", "muted") }
  end
  if row.source then
    prefix = prefix .. "  " .. row.line.gutter
  elseif row.line.indent then
    prefix = prefix .. row.line.indent
    table.remove(parts, 1)
  end
  return { open = ui.span(prefix, row.line.background or "muted") }
end

function M.get(pr)
  local key = M.key(pr)
  local cached = pr.documents[key]
  if cached then
    return cached
  end
  local doc = { buffer = pr.buffers[key], rows = rows(pr), targets = {}, ends = {}, data = pr.data }
  local items = {}
  for i, row in ipairs(doc.rows) do
    doc.targets[row.id] = row
    local parts = { table.unpack(row.line) }
    if not row.line.graphics and not row.line.pixels then
      table.remove(parts, 1)
    end
    local marker = gutter(row, parts)
    if row.line.rule then
      parts = {}
    end
    local fold = row.fold
    local closed = fold
      and not (fold == "Changes" or fold:match("^thread:") or fold:match("^hunk:") or fold:match("^step:"))
    if fold and row.thread then
      closed = row.hunk ~= nil or row.thread.isResolved or row.thread.isOutdated
    end
    local source = row.source and row.source.text
    if source then
      doc.ends[row.hunk] = row.id
      -- Syntax presentation can expand tabs. Keep the exact patch bytes.
      local body = row.line.body
      local text = {}
      for j, part in ipairs(parts) do
        text[j] = part.text
      end
      if table.concat(text) ~= body then
        parts = { ui.span(body) }
      end
    end
    items[i] = {
      id = row.id,
      parent = row.parent,
      folded = closed,
      gutter = marker,
      wrap_words = true,
      lines = {
        {
          id = "text",
          spans = parts,
          version = source,
          prefix = row.line.prefix and ui.span(row.line.prefix, "muted"),
          continuation = row.line.continuation and ui.span(row.line.continuation, "muted"),
          fill = row.line.rule and ui.span("─", "muted"),
        },
      },
    }
  end
  doc.buffer:replace(items)
  pr.documents[key] = doc
  return doc
end

function M.same_revision(pr, data)
  return pr.data == data
    or (
      pr.data
      and data
      and pr.data.headRefOid == data.headRefOid
      and pr.data.baseRefOid == data.baseRefOid
      and pr.data.baseRefName == data.baseRefName
      and pr.data.headRefName == data.headRefName
    )
end

function M.same_thread(old, new)
  return new
    and new.id == old.id
    and new.path == old.path
    and new.line == old.line
    and new.diffSide == old.diffSide
    and new.isOutdated == old.isOutdated
end

-- A refresh can complete between presentation and dispatch. Compare the
-- destination independently of unrelated status, title or clock updates.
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
    or current.commit ~= item.commit
    or current.reply ~= item.reply
  then
    return false
  end
  if item.open_image then
    return false
  end
  if item.thread then
    return M.same_thread(item.thread, current.thread)
  end
  return true
end

function M.hunk(ctx, doc)
  if not doc then
    return ctx:no_target()
  end
  local row = doc.targets[ctx.cursor.item]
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

function M.mount(pr)
  local doc = M.get(pr)
  pr.document = doc
  return ui.document {
    key = "review",
    title = "Pull request",
    buffer = doc.buffer,
    activate_on_click = true,
    navigate = pr.navigation[doc.buffer],
    decorate = function(pos)
      local row = doc.targets[pos.item]
      if row.line.images then
        pr.gallery.load(row)
      end
      if row.line.background or row.line.graphics or row.line.pixels then
        return row.line
      end
    end,
    export_lines = function(lines)
      if pr.documents[M.key(pr)] ~= doc or doc ~= pr.document or not M.same_revision(pr, doc.data) then
        return
      end
      local patch = doc.targets[lines[1].item].source and doc.targets[lines[#lines].item].source
      local out = {}
      for _, line in ipairs(lines) do
        local row = doc.targets[line.item]
        if row.source then
          out[#out + 1] = row.source.text
        elseif not patch or not row.thread then
          out[#out + 1] = line.text
        end
      end
      return table.concat(out, "\n")
    end,
  }
end

return M
