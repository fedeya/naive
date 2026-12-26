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
    local space, rest = parts[1].text:match("^(%s*)[▾▸]+ (.*)$")
    if space then
      prefix = prefix .. space
      parts[1] = ui.span(rest, parts[1].style, parts[1].bold)
    end
    return { open = ui.span(prefix .. "▾ ", "accent"), closed = ui.span(prefix .. "▸ ", "muted") }
  end
  if row.source then
    prefix = prefix .. "  " .. row.line.gutter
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
    local fold = row.fold
    local closed = fold
      and not (fold == "Changes" or fold:match("^thread:") or fold:match("^hunk:") or fold:match("^step:"))
    local source = row.source and row.source.text
    if source then
      doc.ends[row.hunk] = row.id
      -- Syntax presentation can expand tabs. Keep the exact patch bytes.
      local body = source:sub(row.line.gutter:match("[+%- ]$") and row.line.kind ~= "hunk" and 2 or 1)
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
      wrap_words = not source,
      lines = { {
        id = "text",
        spans = parts,
        version = source,
        prefix = row.line.prefix and ui.span(row.line.prefix, "muted"),
        continuation = row.line.continuation and ui.span(row.line.continuation, "muted"),
        fill = row.line.rule and ui.span("─", "muted"),
      } },
    }
  end
  doc.buffer:replace(items)
  pr.documents[key] = doc
  return doc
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
  pr.document, pr.rows = doc, doc.rows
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
      return row.line
    end,
    export_lines = function(lines)
      if not pr.documents[M.key(pr)] or doc ~= pr.document then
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
